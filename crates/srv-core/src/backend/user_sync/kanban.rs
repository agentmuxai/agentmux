// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Kanban's side of the sync layer (SPEC_SHARED_KANBAN_ACROSS_MACHINES §3.3): what a shared board's tasks look
//! like as records in the change log, and the merge rule for each kind of record.
//!
//! [`capture`] reads the Kanban's tables and writes whatever changed since the last capture into the log of the
//! task's board, for the boards this machine shares ([`super::kanban_share`]) and no other: with sharing off a board
//! has no record anywhere. Records are sealed under the collection's key. Taking another machine's records into what
//! is shown here is [`super::kanban_take`].
//!
//! A task has a **home**: the machine that filed it. A record id is one of
//! - `<task>.home`: written once by the home: its number, who filed it and what the home calls itself;
//! - `<task>.life`: state, holder, attempts, result and who it is for, which move together and are the home's alone;
//! - `<task>.<field>`: what any member may edit, one record per field, so two machines editing different fields of a
//!   card both keep their edit;
//! - `<task>.after.<other task>`, and `<task>.event.<machine>.<line>` for a history line, written by that machine;
//! - `board`, `range.<machine>` (numbers, given by the founder) and `member.<machine>` (what a machine calls itself).
//!
//! A lease's expiry is not recorded: every heartbeat would write a row.

use std::collections::{BTreeMap, HashMap};

use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::adapter::{Adapter, AdapterSource, Merge, NewestWins};
use super::kanban_share::{self, Shared};
use super::log::{self, Signer, SyncError};
use super::record::Header;
use super::seal::{self, KeyRing};

/// The kind of a Kanban board's collection.
pub const KIND: &str = "kanban";

/// The lifecycle fields: one record, because they only make sense together, and only the task's home writes it.
pub(super) const LIFE_FIELDS: [&str; 9] =
    ["state", "claimed_by", "claimed_by_uid", "attempts", "result", "target_agent", "target_agent_uid", "target_group", "max_attempts"];

/// Where a task came from: part of its home record, so no other machine can say who filed it or who asked.
pub(super) const ORIGIN_FIELDS: [&str; 8] =
    ["num", "created_at", "created_by", "created_by_uid", "filed_by", "requested_by", "requested_by_kind", "request_text"];

/// What any member may edit, and the table that holds it.
pub(super) const CONTENT_FIELDS: [(&str, &str); 13] = [
    ("title", "db_work_queue"),
    ("payload", "db_work_queue"),
    ("kind", "db_work_queue"),
    ("priority", "db_work_queue"),
    ("not_before", "db_work_queue"),
    ("repo", "db_work_cards"),
    ("branch", "db_work_cards"),
    ("pr_url", "db_work_cards"),
    ("rank", "db_work_cards"),
    ("review_required", "db_work_cards"),
    ("checklist", "db_work_cards"),
    ("question", "db_work_cards"),
    ("note", "db_work_cards"),
];

/// What a capture reads of one shared board: the task's own columns and its card's. The first two columns name the task
/// and its board. Only that board's tasks are read, however many the Kanban holds, and a task with no board is on none.
const TASK_SQL: &str = "SELECT q.id AS id, c.board_id AS board_id,
    q.title, q.payload, q.kind, q.target_agent, q.target_agent_uid, q.target_group, q.priority, q.max_attempts,
    q.created_by, q.created_by_uid, q.not_before, q.created_at,
    q.state, q.claimed_by, q.claimed_by_uid, q.attempts, q.result,
    c.board_num AS num, c.repo, c.branch, c.pr_url, c.rank, c.review_required, c.checklist, c.question, c.note,
    c.requested_by, c.requested_by_kind, c.request_text, c.filed_by
  FROM db_work_cards c JOIN db_work_queue q ON q.id = c.work_id WHERE c.board_id = ?1";

/// What a capture remembers: per task its board, a digest of what was recorded (so an unchanged task costs one
/// lookup) and the record ids written; and per board how far the history lines have been read.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_sync_kanban_seen (
        work_id TEXT PRIMARY KEY,
        board   TEXT NOT NULL,
        hash    TEXT NOT NULL,
        records TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS db_sync_kanban_mark (
        name  TEXT PRIMARY KEY,
        value INTEGER NOT NULL
    );";

/// Creates the log's tables and the Kanban's. All `IF NOT EXISTS`, with no schema version: an older AgentMux never
/// reads them.
pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    log::init(conn)?;
    conn.execute_batch(SCHEMA)?;
    conn.execute_batch(kanban_share::SCHEMA)
}

/// What a capture did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Captured {
    /// Records written (a new value, or a task's first).
    pub written: usize,
    /// Records ended with a tombstone (a task gone, moved to another board, or a dependency taken off).
    pub tombstoned: usize,
}

/// What a capture is run with.
pub struct Capturing<'a> {
    /// The keys of a collection, to seal what is written.
    pub ring_of: &'a dyn Fn(&str) -> KeyRing,
    /// What this machine calls itself.
    pub label: &'a str,
    pub now_ms: i64,
}

/// A task as it is now: its board, its records, and what its home record says if it has none yet.
struct Task {
    board: String,
    records: BTreeMap<String, Value>,
    home: Value,
}

/// A shared board being written to.
struct Target {
    collection: String,
    ring: KeyRing,
}

fn json_of(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Null | ValueRef::Blob(_) => Value::Null,
    }
}

/// The tasks of the boards in `targets`.
fn read_tasks(conn: &Connection, targets: &HashMap<String, Target>, label: &str) -> rusqlite::Result<BTreeMap<String, Task>> {
    let mut stmt = conn.prepare(TASK_SQL)?;
    let names: Vec<String> = stmt.column_names().into_iter().map(|s| s.to_string()).collect();
    let mut deps = conn.prepare("SELECT d.work_id, d.after_id FROM db_work_cards c JOIN db_work_deps d ON d.work_id = c.work_id WHERE c.board_id = ?1")?;
    let mut tasks = BTreeMap::new();
    for board in targets.keys() {
        let mut rows = stmt.query(params![board])?;
        while let Some(r) = rows.next()? {
            let work_id: String = r.get(0)?;
            let mut records = BTreeMap::new();
            let mut life = Map::new();
            let mut home = Map::new();
            home.insert("label".into(), Value::String(label.to_string()));
            for (i, name) in names.iter().enumerate().skip(2) {
                let v = json_of(r.get_ref(i)?);
                if LIFE_FIELDS.contains(&name.as_str()) {
                    life.insert(name.clone(), v);
                } else if ORIGIN_FIELDS.contains(&name.as_str()) {
                    home.insert(name.clone(), v);
                } else {
                    records.insert(format!("{work_id}.{name}"), v);
                }
            }
            records.insert(format!("{work_id}.life"), Value::Object(life));
            tasks.insert(work_id, Task { board: board.clone(), records, home: Value::Object(home) });
        }
        let pairs = deps.query_map(params![board], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for pair in pairs {
            let (work_id, after) = pair?;
            if let Some(t) = tasks.get_mut(&work_id) {
                t.records.insert(format!("{work_id}.after.{after}"), Value::Bool(true));
            }
        }
    }
    Ok(tasks)
}

fn digest(records: &BTreeMap<String, Value>) -> String {
    let bytes = serde_json::to_vec(records).unwrap_or_default();
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// What was last recorded of a task: its board, the digest and the record ids.
struct Seen {
    board: String,
    hash: String,
    records: Vec<String>,
}

fn seen_of(conn: &Connection, work_id: &str) -> rusqlite::Result<Option<Seen>> {
    conn.query_row("SELECT board, hash, records FROM db_sync_kanban_seen WHERE work_id = ?1", params![work_id], |r| {
        let records: String = r.get(2)?;
        Ok(Seen { board: r.get(0)?, hash: r.get(1)?, records: serde_json::from_str(&records).unwrap_or_default() })
    })
    .optional()
}

fn save_seen(conn: &Connection, work_id: &str, task: &Task, hash: &str) -> rusqlite::Result<()> {
    let ids: Vec<&String> = task.records.keys().collect();
    conn.execute(
        "INSERT OR REPLACE INTO db_sync_kanban_seen (work_id, board, hash, records) VALUES (?1, ?2, ?3, ?4)",
        params![work_id, task.board, hash, serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into())],
    )?;
    Ok(())
}

/// Writes a record, sealed, unless its current state already opens to exactly this value. True when it was written.
pub fn write_if_changed(
    conn: &Connection,
    signer: &mut Signer,
    ring: &KeyRing,
    collection: &str,
    record: &str,
    value: &Value,
    now_ms: i64,
) -> Result<bool, SyncError> {
    let body = serde_json::to_vec(value).unwrap_or_default();
    if let Some(cur) = log::current(conn, collection, record)? {
        if !cur.header.tombstone && seal::open(ring, &cur.header, &cur.body).is_ok_and(|plain| *plain == body) {
            return Ok(false);
        }
    }
    log::append_local_with(conn, signer, collection, record, false, now_ms, seal::sealer(ring, &body))?;
    Ok(true)
}

/// Ends a record, if it is live.
fn tombstone(conn: &Connection, signer: &mut Signer, collection: &str, record: &str, now_ms: i64) -> Result<bool, SyncError> {
    match log::current(conn, collection, record)? {
        Some(cur) if !cur.header.tombstone => {
            log::append_local(conn, signer, collection, record, Vec::new(), true, now_ms)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Ends on a board's collection every record a task no longer has there.
fn end_old(conn: &Connection, signer: &mut Signer, to: &Target, records: &[&String], now_ms: i64, out: &mut Captured) -> Result<(), SyncError> {
    for record in records {
        if tombstone(conn, signer, &to.collection, record, now_ms)? {
            out.tombstoned += 1;
        }
    }
    Ok(())
}

fn capture_task(
    conn: &Connection,
    signer: &mut Signer,
    targets: &HashMap<String, Target>,
    work_id: &str,
    task: &Task,
    now_ms: i64,
    out: &mut Captured,
) -> Result<(), SyncError> {
    let hash = digest(&task.records);
    let seen = seen_of(conn, work_id)?;
    if seen.as_ref().is_some_and(|s| s.board == task.board && s.hash == hash) {
        return Ok(());
    }
    let Some(to) = targets.get(&task.board) else { return Ok(()) };
    // The home record first, so it is there before anything only a home may say.
    let home = format!("{work_id}.home");
    if log::current(conn, &to.collection, &home)?.is_none_or(|cur| cur.header.tombstone)
        && write_if_changed(conn, signer, &to.ring, &to.collection, &home, &task.home, now_ms)?
    {
        out.written += 1;
    }
    for (record, value) in &task.records {
        if write_if_changed(conn, signer, &to.ring, &to.collection, record, value, now_ms)? {
            out.written += 1;
        }
    }
    // What the task had before and no longer has: a dependency taken off, or everything when it changed board.
    if let Some(old) = &seen {
        if let Some(was) = targets.get(&old.board) {
            let moved = old.board != task.board;
            let mut gone: Vec<&String> = old.records.iter().filter(|r| moved || !task.records.contains_key(*r)).collect();
            let home = format!("{work_id}.home");
            if moved {
                gone.push(&home);
            }
            end_old(conn, signer, was, &gone, now_ms, out)?;
        }
    }
    save_seen(conn, work_id, task, &hash)?;
    Ok(())
}

/// Ends the records of tasks that are no longer on a shared board (deleted, or moved to a board that is not), on the
/// boards still shared.
fn capture_gone(
    conn: &Connection,
    signer: &mut Signer,
    targets: &HashMap<String, Target>,
    tasks: &BTreeMap<String, Task>,
    now_ms: i64,
    out: &mut Captured,
) -> Result<(), SyncError> {
    let mut stmt = conn.prepare("SELECT work_id, board, records FROM db_sync_kanban_seen")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let gone: Vec<(String, String, String)> = rows.collect::<Result<_, _>>()?;
    for (work_id, board, records) in gone.into_iter().filter(|(w, _, _)| !tasks.contains_key(w)) {
        // A board that is not shared now keeps what was noted, and is brought up to date when it is shared again.
        let Some(was) = targets.get(&board) else { continue };
        let ids: Vec<String> = serde_json::from_str(&records).unwrap_or_default();
        let home = format!("{work_id}.home");
        let all: Vec<&String> = ids.iter().chain(std::iter::once(&home)).collect();
        end_old(conn, signer, was, &all, now_ms, out)?;
        conn.execute("DELETE FROM db_sync_kanban_seen WHERE work_id = ?1", params![work_id])?;
    }
    Ok(())
}

const EVENT_BATCH: i64 = 500;

fn mark_of(conn: &Connection, name: &str) -> rusqlite::Result<i64> {
    let v: Option<i64> = conn.query_row("SELECT value FROM db_sync_kanban_mark WHERE name = ?1", params![name], |r| r.get(0)).optional()?;
    Ok(v.unwrap_or(0))
}

/// A board's history lines are written once each, after the id of the last one looked at for that board. Only the lines
/// of that board's tasks are read (the cards lead the join), and a line that was copied here from another machine is
/// passed over.
fn capture_events(conn: &Connection, signer: &mut Signer, board: &str, to: &Target, now_ms: i64, out: &mut Captured) -> Result<(), SyncError> {
    let mark = format!("events.{board}");
    let newest: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM db_work_events", [], |r| r.get(0))?;
    loop {
        let after = mark_of(conn, &mark)?;
        let mut stmt = conn.prepare_cached(
            "SELECT e.id, e.work_id, e.at, e.actor, e.actor_kind, e.kind, e.from_state, e.to_state, e.body
               FROM db_work_cards c CROSS JOIN db_work_events e ON e.work_id = c.work_id
              WHERE c.board_id = ?1 AND e.id > ?2 AND e.id NOT IN (SELECT id FROM db_sync_kanban_event)
              ORDER BY e.id LIMIT ?3",
        )?;
        let lines = stmt
            .query_map(params![board, after, EVENT_BATCH], |r| {
                let body = json!({
                    "at": r.get::<_, i64>(2)?, "actor": r.get::<_, String>(3)?, "actor_kind": r.get::<_, String>(4)?,
                    "kind": r.get::<_, String>(5)?, "from_state": r.get::<_, String>(6)?, "to_state": r.get::<_, String>(7)?,
                    "body": r.get::<_, String>(8)?,
                });
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, body))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, work_id, body) in &lines {
            let record = format!("{work_id}.event.{}.{id}", signer.machine);
            if write_if_changed(conn, signer, &to.ring, &to.collection, &record, body, now_ms)? {
                out.written += 1;
            }
        }
        let done = (lines.len() as i64) < EVENT_BATCH;
        let last = lines.last().map_or(after, |l| l.0);
        let reached = if done { last.max(newest) } else { last };
        conn.execute("INSERT OR REPLACE INTO db_sync_kanban_mark (name, value) VALUES (?1, ?2)", params![mark, reached])?;
        if done {
            return Ok(());
        }
    }
}

/// Writes into the log whatever changed on the shared boards since the last capture. Safe to run again at any time: a
/// record is written only when its value differs from what the log holds, so a run that stopped half way is finished
/// by the next.
pub fn capture(conn: &Connection, signer: &mut Signer, with: &Capturing) -> Result<Captured, SyncError> {
    let mut targets = HashMap::new();
    for Shared { board_id, collection, .. } in kanban_share::shared(conn)? {
        log::ensure_collection(conn, &collection, KIND, with.now_ms)?;
        let ring = (with.ring_of)(&collection);
        targets.insert(board_id, Target { collection, ring });
    }
    let mut out = Captured::default();
    if targets.is_empty() {
        return Ok(out);
    }
    for to in targets.values() {
        let record = format!("member.{}", signer.machine);
        if write_if_changed(conn, signer, &to.ring, &to.collection, &record, &json!({ "label": with.label }), with.now_ms)? {
            out.written += 1;
        }
    }
    let tasks = read_tasks(conn, &targets, with.label)?;
    for (work_id, task) in &tasks {
        capture_task(conn, signer, &targets, work_id, task, with.now_ms, &mut out)?;
    }
    capture_gone(conn, signer, &targets, &tasks, with.now_ms, &mut out)?;
    for (board, to) in &targets {
        capture_events(conn, signer, board, to, with.now_ms, &mut out)?;
    }
    Ok(out)
}

/// The machine whose home record for `task` is current in `collection`.
pub(super) fn home_of(conn: &Connection, collection: &str, task: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT origin FROM db_sync_state WHERE collection = ?1 AND record = ?2",
        params![collection, format!("{task}.home")],
        |r| r.get(0),
    )
    .optional()
}

/// The Kanban's merge rule. The newest version of a record is current, within who may write it: a history line
/// belongs to the machine it names and is written once; a member's name to that member; the board and the number
/// ranges to the founder; a task's home record, its lifecycle and its deletion to its home. A dependency is any
/// member's. A record from a machine that may not write it stays in the log, changes nothing and is counted.
pub struct KanbanAdapter<'a> {
    pub conn: &'a Connection,
}

impl KanbanAdapter<'_> {
    fn may_write(&self, local: Option<&Header>, incoming: &Header) -> rusqlite::Result<bool> {
        let (record, origin) = (incoming.record.as_str(), incoming.origin.as_str());
        if let Some((_, line)) = record.split_once(".event.") {
            return Ok(line.rsplit_once('.').is_some_and(|(machine, _)| machine == origin));
        }
        if record == "board" || record.starts_with("range.") {
            return Ok(kanban_share::founder_of(self.conn, &incoming.collection)?.as_deref() == Some(origin));
        }
        if let Some(machine) = record.strip_prefix("member.") {
            return Ok(machine == origin);
        }
        let Some((task, field)) = record.split_once('.') else { return Ok(false) };
        if field.starts_with("after.") {
            return Ok(true);
        }
        if field == "home" {
            return Ok(local.is_none_or(|l| l.origin == origin));
        }
        if field == "life" || incoming.tombstone {
            return Ok(home_of(self.conn, &incoming.collection, task)?.as_deref() == Some(origin));
        }
        Ok(true)
    }
}

impl Adapter for KanbanAdapter<'_> {
    fn merge(&self, local: Option<&Header>, incoming: &Header) -> Merge {
        if !self.may_write(local, incoming).unwrap_or(false) {
            kanban_share::count_dropped(self.conn, &incoming.collection);
            return Merge::KeptLocal;
        }
        match local {
            Some(_) if incoming.record.contains(".event.") => Merge::KeptLocal,
            _ => NewestWins.merge(local, incoming),
        }
    }
}

/// Where a round gets the Kanban's adapter: built over the connection each step holds.
pub struct KanbanSource;

impl AdapterSource for KanbanSource {
    fn with(&self, conn: &Connection, f: &mut dyn FnMut(&dyn Adapter)) {
        f(&KanbanAdapter { conn })
    }
}
