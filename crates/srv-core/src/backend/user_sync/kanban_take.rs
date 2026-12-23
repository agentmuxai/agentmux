// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Taking what other machines wrote about a shared board into what this machine shows
//! (SPEC_SHARED_KANBAN_ACROSS_MACHINES §3.3).
//!
//! Only records the log holds as current are read, and the log takes a record only when its signature, its member and
//! its key epoch check out, and makes it current only if its writer may write it ([`super::kanban::KanbanAdapter`]).
//! Each board is taken in one transaction and touches only that board:
//! - a task of this machine takes what others may edit; its state, holder and result are never touched;
//! - a task of another machine is kept in `db_sync_kanban_remote`, never in the task queue, so nothing here can claim
//!   or start it;
//! - what happens here on behalf of another machine is recorded under that machine's name, never as this
//!   machine's person.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::kanban::{home_of, CONTENT_FIELDS};
use super::kanban_share::{self, Shared};
use super::log;
use super::seal::{self, KeyRing};
use crate::backend::storage::work_board::requested;
use crate::backend::vault::sharing::clean_label;

/// How much of an overwritten value the history keeps.
const WAS_KEPT: usize = 2000;
/// The one kind every line copied from another machine is kept under. Some readers take meaning from a line's kind (a
/// start, a completion, a release, an accept), and none of those happened here.
const THEIR_KIND: &str = "reported";

/// What a take is run with.
pub struct Taking<'a> {
    /// The keys of a collection, to open what was received.
    pub ring_of: &'a dyn Fn(&str) -> KeyRing,
    /// This machine's id.
    pub me: &'a str,
    pub now_ms: i64,
}

/// What a take did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    /// Records that changed something shown here.
    pub changed: usize,
    /// Records that will not open yet: their key has not come. They are read again next time.
    pub waiting: usize,
}

/// A record being taken: the board it is for, its name, who wrote it, and what it says (None: it was ended).
struct Incoming<'a> {
    board: &'a Shared,
    record: &'a str,
    origin: &'a str,
    value: Option<Value>,
}

/// Takes everything new on every shared board.
pub fn take(conn: &Connection, with: &Taking) -> rusqlite::Result<Taken> {
    let mut out = Taken::default();
    for board in kanban_share::shared(conn)? {
        let ring = (with.ring_of)(&board.collection);
        let tx = conn.unchecked_transaction()?;
        take_board(&tx, &board, &ring, with, &mut out)?;
        tx.commit()?;
    }
    Ok(out)
}

/// The records whose current version this machine has not taken.
fn unread(conn: &Connection, collection: &str) -> rusqlite::Result<Vec<(String, String, u64)>> {
    let mut stmt = conn.prepare(
        "SELECT s.record, s.origin, s.seq FROM db_sync_state s
           LEFT JOIN db_sync_kanban_applied a ON a.collection = s.collection AND a.record = s.record
          WHERE s.collection = ?1 AND (a.origin IS NULL OR a.origin != s.origin OR a.seq != s.seq)
          ORDER BY s.record",
    )?;
    let rows = stmt.query_map(params![collection], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64)))?;
    rows.collect()
}

fn mark(conn: &Connection, collection: &str, record: &str, origin: &str, seq: u64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO db_sync_kanban_applied (collection, record, origin, seq) VALUES (?1, ?2, ?3, ?4)",
        params![collection, record, origin, seq as i64],
    )?;
    Ok(())
}

fn take_board(conn: &Connection, board: &Shared, ring: &KeyRing, with: &Taking, out: &mut Taken) -> rusqlite::Result<()> {
    if !ensure_board(conn, board, ring, with)? {
        return Ok(());
    }
    for (record, origin, seq) in unread(conn, &board.collection)? {
        let Some(rec) = log::get(conn, &board.collection, &origin, seq)? else { continue };
        let value = if rec.header.tombstone {
            None
        } else {
            let Ok(plain) = seal::open(ring, &rec.header, &rec.body) else {
                out.waiting += 1;
                continue;
            };
            serde_json::from_slice::<Value>(&plain).ok()
        };
        let incoming = Incoming { board, record: &record, origin: &origin, value };
        if dispatch(conn, &incoming, ring, with)? {
            out.changed += 1;
        }
        mark(conn, &board.collection, &record, &origin, seq)?;
    }
    Ok(())
}

/// The board's row on a machine that joined it: made once the founder has said its name and given this machine its
/// range of numbers, so no card can be filed under a number that is not this machine's.
fn ensure_board(conn: &Connection, board: &Shared, ring: &KeyRing, with: &Taking) -> rusqlite::Result<bool> {
    let there: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM db_boards WHERE id = ?1)", params![board.board_id], |r| r.get(0))?;
    if there || board.founder == with.me {
        return Ok(there);
    }
    let name = kanban_share::value_of(conn, ring, &board.collection, "board")?;
    let range = kanban_share::value_of(conn, ring, &board.collection, &format!("range.{}", with.me))?;
    let name = name.as_ref().and_then(|v| v.get("name")).and_then(Value::as_str).map(clean_label).filter(|n| !n.is_empty());
    let (Some(name), Some(first)) = (name, range.as_ref().and_then(|v| v.get("first")).and_then(Value::as_i64)) else { return Ok(false) };
    conn.execute(
        "INSERT INTO db_boards (id, slug, name, next_num, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, '', ?5, ?5)",
        params![board.board_id, free_slug(conn, &name)?, name, first, with.now_ms],
    )?;
    Ok(true)
}

/// A slug no board here has, from the board's name.
fn free_slug(conn: &Connection, name: &str) -> rusqlite::Result<String> {
    let base = crate::backend::storage::work_boards::slug_of(name);
    let base: String = base.chars().take(20).collect();
    let mut slug = base.clone();
    let mut n = 2;
    while conn.query_row("SELECT EXISTS (SELECT 1 FROM db_boards WHERE slug = ?1)", params![slug], |r| r.get::<_, bool>(0))? {
        slug = format!("{base}-{n}");
        n += 1;
    }
    Ok(slug)
}

/// What a machine calls itself, for the lines that name it.
pub fn label_of(conn: &Connection, ring: &KeyRing, collection: &str, machine: &str) -> rusqlite::Result<String> {
    let value = kanban_share::value_of(conn, ring, collection, &format!("member.{machine}"))?;
    let label = value.as_ref().and_then(|v| v.get("label")).and_then(Value::as_str).map(clean_label).unwrap_or_default();
    Ok(if label.is_empty() { "another computer".to_string() } else { label })
}

fn dispatch(conn: &Connection, incoming: &Incoming, ring: &KeyRing, with: &Taking) -> rusqlite::Result<bool> {
    if incoming.record == "board" || incoming.record.starts_with("range.") || incoming.record.starts_with("member.") {
        return Ok(false);
    }
    let Some((task, field)) = incoming.record.split_once('.') else { return Ok(false) };
    // The board this task is on here, if it is one of this machine's own.
    let here: Option<String> = conn
        .query_row(
            "SELECT COALESCE(c.board_id, '') FROM db_work_queue q LEFT JOIN db_work_cards c ON c.work_id = q.id WHERE q.id = ?1",
            params![task],
            |r| r.get(0),
        )
        .optional()?;
    match here {
        // What this machine wrote of its own tasks is already in its tables. (What it wrote of another machine's card
        // is not: that goes into the card as anyone's edit does.)
        Some(_) if incoming.origin == with.me => Ok(false),
        // A record of one board never touches a task of another.
        Some(on) if on != incoming.board.board_id => {
            kanban_share::count_dropped(conn, &incoming.board.collection);
            Ok(false)
        }
        Some(_) => own_task(conn, incoming, ring, with, task, field),
        None => other_task(conn, incoming, with, task, field),
    }
}

/// A record about one of this machine's own tasks.
fn own_task(conn: &Connection, incoming: &Incoming, ring: &KeyRing, with: &Taking, task: &str, field: &str) -> rusqlite::Result<bool> {
    if let Some(after) = field.strip_prefix("after.") {
        return set_dependency(conn, task, after, incoming.value.is_some());
    }
    let label = label_of(conn, ring, &incoming.board.collection, incoming.origin)?;
    if field.starts_with("event.") {
        return copy_event(conn, task, &label, incoming.value.as_ref());
    }
    let Some((column, table)) = CONTENT_FIELDS.iter().find(|(name, _)| *name == field).copied() else { return Ok(false) };
    let Some(value) = incoming.value.as_ref() else { return Ok(false) };
    edit_content(conn, incoming, with, task, (column, table), value, &label)
}

fn set_dependency(conn: &Connection, task: &str, after: &str, on: bool) -> rusqlite::Result<bool> {
    let changed = if on {
        // Only on a task that is here too: a claim here could not tell when another machine's task is done.
        conn.execute(
            "INSERT OR IGNORE INTO db_work_deps (work_id, after_id) SELECT ?1, id FROM db_work_queue WHERE id = ?2",
            params![task, after],
        )?
    } else {
        conn.execute("DELETE FROM db_work_deps WHERE work_id = ?1 AND after_id = ?2", params![task, after])?
    };
    Ok(changed > 0)
}

/// A value as the column holds it, or None when it is not of a kind the column takes.
fn column_value(column: &str, value: &Value) -> Option<rusqlite::types::Value> {
    use rusqlite::types::Value as Sql;
    match column {
        "priority" | "review_required" => value.as_i64().map(Sql::Integer),
        "not_before" => value.as_i64().map(Sql::Integer).or_else(|| value.is_null().then_some(Sql::Null)),
        "rank" => value.as_f64().map(Sql::Real).or_else(|| value.is_null().then_some(Sql::Null)),
        _ => value.as_str().map(|s| Sql::Text(s.to_string())),
    }
}

fn shown(value: &rusqlite::types::Value) -> String {
    use rusqlite::types::Value as Sql;
    match value {
        Sql::Text(t) => t.chars().take(WAS_KEPT).collect(),
        Sql::Integer(i) => i.to_string(),
        Sql::Real(f) => f.to_string(),
        Sql::Null | Sql::Blob(_) => "nothing".to_string(),
    }
}

/// An edit made on another machine to one of this machine's tasks. The history keeps what it replaced, under the other
/// machine's name. New words in the title or the brief are that machine's: a later start quotes them as its own.
fn edit_content(
    conn: &Connection,
    incoming: &Incoming,
    with: &Taking,
    task: &str,
    (column, table): (&str, &str),
    value: &Value,
    label: &str,
) -> rusqlite::Result<bool> {
    let key = if table == "db_work_queue" { "id" } else { "work_id" };
    // `column` and `table` come from CONTENT_FIELDS, never from the record.
    let was: Option<rusqlite::types::Value> =
        conn.query_row(&format!("SELECT {column} FROM {table} WHERE {key} = ?1"), params![task], |r| r.get(0)).optional()?;
    let (Some(was), Some(now)) = (was, column_value(column, value)) else { return Ok(false) };
    if was == now {
        return Ok(false);
    }
    // The brief is fixed once someone has taken the task.
    if column == "payload" && conn.query_row("SELECT attempts > 0 FROM db_work_queue WHERE id = ?1", params![task], |r| r.get::<_, bool>(0))? {
        kanban_share::count_dropped(conn, &incoming.board.collection);
        // The next capture writes this machine's brief back over the other one.
        conn.execute("DELETE FROM db_sync_kanban_seen WHERE work_id = ?1", params![task])?;
        return Ok(false);
    }
    conn.execute(&format!("UPDATE {table} SET {column} = ?2 WHERE {key} = ?1"), params![task, now])?;
    if column == "title" || column == "payload" {
        conn.execute("UPDATE db_work_cards SET filed_by = ?2 WHERE work_id = ?1", params![task, format!("computer {label}")])?;
    }
    conn.execute("UPDATE db_work_queue SET updated_at = ?2 WHERE id = ?1", params![task, with.now_ms])?;
    conn.execute("UPDATE db_work_cards SET updated_at = ?2 WHERE work_id = ?1", params![task, with.now_ms])?;
    let what = if column == "title" { "changed the title".to_string() } else { format!("changed {column}") };
    let line = json!({
        "at": with.now_ms, "actor": "", "actor_kind": "computer", "kind": "edited", "from_state": "", "to_state": "",
        "body": format!("{what}; it was: {}", shown(&was)),
    });
    add_line(conn, task, &format!("computer {label}"), "computer", &line)?;
    Ok(true)
}

/// Adds a history line that came from another machine, and notes it so it is never sent back as this machine's.
fn add_line(conn: &Connection, task: &str, actor: &str, actor_kind: &str, line: &Value) -> rusqlite::Result<()> {
    let text = |key: &str| line.get(key).and_then(Value::as_str).unwrap_or_default();
    conn.execute(
        "INSERT INTO db_work_events (work_id, at, actor, actor_kind, kind, from_state, to_state, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![task, line.get("at").and_then(Value::as_i64).unwrap_or(0), actor, actor_kind, text("kind"), text("from_state"), text("to_state"), text("body")],
    )?;
    conn.execute("INSERT OR IGNORE INTO db_sync_kanban_event (id) VALUES (?1)", params![conn.last_insert_rowid()])?;
    Ok(())
}

/// Who did a line written on another machine: that machine's person or agent, never this machine's person.
fn their_actor(line: &Value, label: &str) -> (String, &'static str) {
    let text = |key: &str| line.get(key).and_then(Value::as_str).unwrap_or_default();
    if text("actor_kind") == requested::OPERATOR {
        (format!("the person on {label}"), "person")
    } else {
        (format!("{} on {label}", clean_label(text("actor"))), "computer")
    }
}

/// A line another machine wrote on one of this machine's tasks: its words are kept, under [`THEIR_KIND`].
fn copy_event(conn: &Connection, task: &str, label: &str, line: Option<&Value>) -> rusqlite::Result<bool> {
    let Some(line) = line else { return Ok(false) };
    let (actor, actor_kind) = their_actor(line, label);
    let text = |key: &str| line.get(key).and_then(Value::as_str).unwrap_or_default();
    let (was, said) = (clean_label(text("kind")), text("body"));
    let body = match (was.is_empty(), said.is_empty()) {
        (false, false) => format!("{was}: {said}"),
        (false, true) => was,
        (true, _) => said.to_string(),
    };
    let kept = json!({ "at": line.get("at").cloned().unwrap_or_default(), "kind": THEIR_KIND, "body": body });
    add_line(conn, task, &actor, actor_kind, &kept)?;
    Ok(true)
}

/// A record about a task of another machine: kept as that machine's card.
fn other_task(conn: &Connection, incoming: &Incoming, with: &Taking, task: &str, field: &str) -> rusqlite::Result<bool> {
    if field.starts_with("event.") || home_of(conn, &incoming.board.collection, task)?.as_deref() == Some(with.me) {
        // A line of another machine's card is read from the log; a task deleted here stays deleted.
        return Ok(false);
    }
    // Where a card stands is shown only as its home says it.
    if field == "life" && home_of(conn, &incoming.board.collection, task)?.as_deref() != Some(incoming.origin) {
        return Ok(false);
    }
    if field == "home" && incoming.value.is_none() {
        let gone = conn.execute("DELETE FROM db_sync_kanban_remote WHERE work_id = ?1 AND board = ?2", params![task, incoming.board.board_id])?;
        return Ok(gone > 0);
    }
    let held: Option<(String, String, String)> = conn
        .query_row("SELECT board, home, fields FROM db_sync_kanban_remote WHERE work_id = ?1", params![task], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    if held.is_none() && incoming.value.is_none() {
        return Ok(false);
    }
    let (board, mut home, fields) = held.unwrap_or_else(|| (incoming.board.board_id.clone(), String::new(), "{}".into()));
    if board != incoming.board.board_id {
        kanban_share::count_dropped(conn, &incoming.board.collection);
        return Ok(false);
    }
    let mut fields: Map<String, Value> = serde_json::from_str(&fields).unwrap_or_default();
    merge_into(&mut fields, field, incoming.value.as_ref());
    if field == "home" {
        home = incoming.origin.to_string();
    }
    conn.execute(
        "INSERT OR REPLACE INTO db_sync_kanban_remote (work_id, board, home, fields, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![task, board, home, Value::Object(fields).to_string(), with.now_ms],
    )?;
    Ok(true)
}

/// Sets one record's value in a card's fields. A home or lifecycle record holds several; a dependency is one of a list.
fn merge_into(fields: &mut Map<String, Value>, field: &str, value: Option<&Value>) {
    if let Some(after) = field.strip_prefix("after.") {
        let mut list: Vec<Value> = fields.get("after").and_then(Value::as_array).cloned().unwrap_or_default();
        list.retain(|a| a.as_str() != Some(after));
        if value.is_some() {
            list.push(Value::String(after.to_string()));
        }
        fields.insert("after".into(), Value::Array(list));
    } else if field == "home" || field == "life" {
        if let Some(Value::Object(many)) = value {
            fields.extend(many.clone());
        }
    } else if let Some(value) = value {
        fields.insert(field.to_string(), value.clone());
    } else {
        fields.remove(field);
    }
}
