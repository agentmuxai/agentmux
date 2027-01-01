// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Epics: a goal with an end, and its tasks (docs/specs/SPEC_KANBAN_EPICS_2026_12_31.md). An epic is not a task row,
//! so claiming, reminders and counts need not learn to skip it. A task is in one epic at most.
//!
//! The two tables are made on open with no schema version step, as [`super::work_done`]'s are: a step would make an
//! older AgentMux sharing this store refuse the whole store.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::work_boards::Board;
use super::work_queue::work_state;
use super::StoreError;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS db_work_epics (
    num        INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL,
    goal       TEXT NOT NULL DEFAULT '',
    done_when  TEXT NOT NULL DEFAULT '[]',
    owner      TEXT NOT NULL DEFAULT '',
    owner_uid  TEXT NOT NULL DEFAULT '',
    state      TEXT NOT NULL DEFAULT 'open',
    created_by TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL DEFAULT 0,
    closed_by  TEXT NOT NULL DEFAULT '',
    closed_at  INTEGER
);
CREATE TABLE IF NOT EXISTS db_work_card_epics (
    work_id  TEXT PRIMARY KEY,
    epic_num INTEGER NOT NULL,
    added_at INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_work_card_epics ON db_work_card_epics(epic_num);
";

/// "+N added" counts the tasks added in this long.
const RECENT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// How an epic is written: `E3`.
pub fn epic_ref(num: i64) -> String {
    format!("E{num}")
}

/// `E3` (or `e3`) as its number. A task ref (`#3`, `3`) is not one.
pub fn epic_num(text: &str) -> Option<i64> {
    let rest = text.trim().strip_prefix(['E', 'e'])?;
    rest.parse::<i64>().ok().filter(|n| *n > 0)
}

/// Where an epic's history lines are kept in `db_work_events`; no task has such an id.
fn events_id(num: i64) -> String {
    format!("epic:{num}")
}

/// Who is asking. The person sees every epic; an agent only those whose every task is on a board it sees.
#[derive(Debug, Clone, Copy)]
pub enum EpicReader<'a> {
    Person,
    Agent { id: &'a str, uid: &'a str },
    /// A foreman or a leader: an agent that also sees an epic with no task yet, to fill it.
    Leader { id: &'a str, uid: &'a str },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Epic {
    pub num: i64,
    pub name: String,
    pub goal: String,
    pub done_when: Vec<String>,
    pub owner: String,
    pub owner_uid: String,
    /// `open` or `closed`.
    pub state: String,
    pub created_by: String,
    pub created_at: i64,
    pub closed_by: String,
    pub closed_at: Option<i64>,
}

/// What an epic is made with.
#[derive(Debug, Clone, Default)]
pub struct NewEpic {
    pub name: String,
    pub goal: String,
    pub done_when: Vec<String>,
    pub owner: String,
    pub owner_uid: String,
}

/// An epic with how its tasks stand. Cancelled tasks are listed in `task_ids` and counted nowhere else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpicSummary {
    #[serde(flatten)]
    pub epic: Epic,
    pub epic_ref: String,
    pub done: i64,
    pub doing: i64,
    pub todo: i64,
    /// Tasks that wait on a person: a question, or a review only a person can give.
    pub waiting: i64,
    pub added_recently: i64,
    /// When a task of it last moved; 0 with no task.
    pub last_moved_at: i64,
    pub task_ids: Vec<String>,
}

const EPIC_COLS: &str =
    "num, name, goal, done_when, owner, owner_uid, state, created_by, created_at, closed_by, closed_at";

fn row_to_epic(r: &rusqlite::Row) -> rusqlite::Result<Epic> {
    let done_when: String = r.get("done_when")?;
    Ok(Epic {
        num: r.get("num")?,
        name: r.get("name")?,
        goal: r.get("goal")?,
        done_when: serde_json::from_str(&done_when).unwrap_or_default(),
        owner: r.get("owner")?,
        owner_uid: r.get("owner_uid")?,
        state: r.get("state")?,
        created_by: r.get("created_by")?,
        created_at: r.get("created_at")?,
        closed_by: r.get("closed_by")?,
        closed_at: r.get("closed_at")?,
    })
}

fn find(conn: &Connection, num: i64) -> Result<Option<Epic>, StoreError> {
    let sql = format!("SELECT {EPIC_COLS} FROM db_work_epics WHERE num = ?1");
    Ok(conn.query_row(&sql, params![num], row_to_epic).optional()?)
}

/// The boards the tasks of each epic (or of one) are on; a card with no board yet is on the default one. A link whose
/// task is gone counts for nothing: an older AgentMux deletes a board without knowing this table.
fn boards_of(conn: &Connection, only: Option<i64>) -> Result<HashMap<i64, HashSet<String>>, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT l.epic_num, COALESCE(NULLIF(c.board_id, ''), (SELECT id FROM db_boards WHERE is_default = 1), '')
           FROM db_work_card_epics l
           JOIN db_work_queue q ON q.id = l.work_id
           LEFT JOIN db_work_cards c ON c.work_id = l.work_id
          WHERE ?1 IS NULL OR l.epic_num = ?1",
    )?;
    let mut out: HashMap<i64, HashSet<String>> = HashMap::new();
    let rows = stmt.query_map(params![only], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (num, board) = row?;
        out.entry(num).or_default().insert(board);
    }
    Ok(out)
}

/// An epic with no task yet is for its owner, its maker and those who lead: its name may describe work on a board
/// others don't see.
fn sees(reader: EpicReader, epic: &Epic, on: Option<&HashSet<String>>, boards: &[Board]) -> bool {
    let (id, uid, leads) = match reader {
        EpicReader::Person => return true,
        EpicReader::Agent { id, uid } => (id, uid, false),
        EpicReader::Leader { id, uid } => (id, uid, true),
    };
    let is_me = |name: &str| !id.is_empty() && name.eq_ignore_ascii_case(id);
    match on {
        Some(on) => on.iter().all(|b| boards.iter().any(|have| &have.id == b && have.visible_to(id, uid))),
        None => leads || is_me(&epic.owner) || (!uid.is_empty() && epic.owner_uid == uid) || is_me(&epic.created_by),
    }
}

fn summaries(conn: &Connection, epics: Vec<Epic>, now_ms: i64) -> Result<Vec<EpicSummary>, StoreError> {
    let mut by_num: HashMap<i64, EpicSummary> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT l.epic_num, q.id, q.state, q.updated_at, l.added_at, COALESCE(c.review_required, 0)
           FROM db_work_card_epics l
           JOIN db_work_queue q ON q.id = l.work_id
           LEFT JOIN db_work_cards c ON c.work_id = l.work_id
          ORDER BY c.num",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, bool>(5)?,
        ))
    })?;
    for row in rows {
        let (num, id, state, moved, added, review_required) = row?;
        let s = by_num.entry(num).or_default();
        s.task_ids.push(id);
        if state == work_state::CANCELLED {
            continue;
        }
        match state.as_str() {
            work_state::DONE => s.done += 1,
            work_state::CLAIMED | work_state::BLOCKED | work_state::REVIEW => s.doing += 1,
            _ => s.todo += 1,
        }
        if state == work_state::BLOCKED || (state == work_state::REVIEW && review_required) {
            s.waiting += 1;
        }
        if added >= now_ms - RECENT_MS {
            s.added_recently += 1;
        }
        s.last_moved_at = s.last_moved_at.max(moved);
    }
    Ok(epics
        .into_iter()
        .map(|epic| {
            let mut s = by_num.remove(&epic.num).unwrap_or_default();
            s.epic_ref = epic_ref(epic.num);
            s.epic = epic;
            s
        })
        .collect())
}

/// Each board's id and who sees it, archived ones too: their tasks are still in their epics.
fn all_boards(conn: &Connection) -> Result<Vec<Board>, StoreError> {
    let mut stmt = conn.prepare("SELECT id, agents FROM db_boards")?;
    let boards = stmt.query_map([], |r| {
        let agents: String = r.get(1)?;
        // A list that doesn't read is nobody's, not everybody's.
        let agents = match agents.as_str() {
            "" => Vec::new(),
            // A NUL, which no agent's name or UID is: an asker known by UID alone has an empty name.
            list => serde_json::from_str(list).unwrap_or_else(|_| vec!["\0".to_string()]),
        };
        Ok(Board { id: r.get(0)?, agents, ..Default::default() })
    })?;
    Ok(boards.collect::<Result<_, _>>()?)
}

impl Store {
    pub fn work_epic_create(&self, new: &NewEpic, by: &str, now_ms: i64) -> Result<Epic, StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_work_epics (name, goal, done_when, owner, owner_uid, created_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                new.name,
                new.goal,
                serde_json::to_string(&new.done_when).unwrap_or_else(|_| "[]".into()),
                new.owner,
                new.owner_uid,
                by,
                now_ms
            ],
        )?;
        find(&conn, conn.last_insert_rowid())?.ok_or(StoreError::NotFound)
    }

    /// The epics `reader` sees, open ones first, then newest. A failed read is an error, never an empty list.
    pub fn work_epics_for(&self, reader: EpicReader, now_ms: i64) -> Result<Vec<EpicSummary>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = format!("SELECT {EPIC_COLS} FROM db_work_epics ORDER BY state = 'closed', num DESC");
        let epics: Vec<Epic> = conn.prepare(&sql)?.query_map([], row_to_epic)?.collect::<Result<_, _>>()?;
        let (on, boards) = (boards_of(&conn, None)?, all_boards(&conn)?);
        let seen = epics.into_iter().filter(|e| sees(reader, e, on.get(&e.num), &boards)).collect();
        summaries(&conn, seen, now_ms)
    }

    /// One epic, `None` both when there is no such epic and when `reader` must not learn of it.
    pub fn work_epic_for(&self, num: i64, reader: EpicReader, now_ms: i64) -> Result<Option<EpicSummary>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let Some(epic) = find(&conn, num)? else { return Ok(None) };
        let (on, boards) = (boards_of(&conn, Some(num))?, all_boards(&conn)?);
        if !sees(reader, &epic, on.get(&num), &boards) {
            return Ok(None);
        }
        Ok(summaries(&conn, vec![epic], now_ms)?.pop())
    }

    /// Change what is named; `NotFound` for an epic that isn't there.
    pub fn work_epic_edit(&self, num: i64, name: Option<&str>, goal: Option<&str>, done_when: Option<&[String]>) -> Result<(), StoreError> {
        let points = done_when.map(|p| serde_json::to_string(p).unwrap_or_else(|_| "[]".into()));
        let conn = self.conn().lock().unwrap();
        let changed = conn.execute(
            "UPDATE db_work_epics SET name = COALESCE(?2, name), goal = COALESCE(?3, goal), done_when = COALESCE(?4, done_when)
              WHERE num = ?1",
            params![num, name, goal, points],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    /// The epic a task is in, whoever asks. Callers that answer an agent use [`Store::work_epic_line`].
    pub fn work_epic_of(&self, work_id: &str) -> Result<Option<i64>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn
            .query_row("SELECT epic_num FROM db_work_card_epics WHERE work_id = ?1", params![work_id], |r| r.get(0))
            .optional()?)
    }

    /// "Part of E3: <name>", the line `claim` and `get` add for a task in an epic the reader sees.
    pub fn work_epic_line(&self, work_id: &str, reader: EpicReader, now_ms: i64) -> Result<Option<String>, StoreError> {
        let Some(num) = self.work_epic_of(work_id)? else { return Ok(None) };
        let seen = self.work_epic_for(num, reader, now_ms)?;
        Ok(seen.map(|s| format!("Part of {}: {}", s.epic_ref, s.epic.name)))
    }

    /// Put a task in an epic, taking it out of any other. `NotFound` for an epic that isn't there.
    pub fn work_epic_add_task(&self, num: i64, work_id: &str, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        if find(&conn, num)?.is_none() {
            return Err(StoreError::NotFound);
        }
        conn.execute(
            "INSERT INTO db_work_card_epics (work_id, epic_num, added_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(work_id) DO UPDATE SET epic_num = excluded.epic_num, added_at = excluded.added_at",
            params![work_id, num, now_ms],
        )?;
        Ok(())
    }

    /// Take a task out of its epic; false when it was in none.
    pub fn work_epic_remove_task(&self, work_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("DELETE FROM db_work_card_epics WHERE work_id = ?1", params![work_id])? > 0)
    }

    /// The epic a follow-up joins: the held tasks that are in an epic, on the board it files on, are all in one, and
    /// the holder sees it.
    pub fn work_epic_for_follow_up(
        &self,
        held: &[String],
        board_id: &str,
        reader: EpicReader,
        now_ms: i64,
    ) -> Result<Option<i64>, StoreError> {
        let mut found = HashSet::new();
        {
            let conn = self.conn().lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT l.epic_num FROM db_work_card_epics l JOIN db_work_cards c ON c.work_id = l.work_id
                  WHERE l.work_id = ?1
                    AND COALESCE(NULLIF(c.board_id, ''), (SELECT id FROM db_boards WHERE is_default = 1)) = ?2",
            )?;
            for id in held {
                if let Some(num) = stmt.query_row(params![id, board_id], |r| r.get::<_, i64>(0)).optional()? {
                    found.insert(num);
                }
            }
        }
        let [num] = found.into_iter().collect::<Vec<_>>()[..] else { return Ok(None) };
        Ok(self.work_epic_for(num, reader, now_ms)?.filter(|s| s.epic.state == "open").map(|_| num))
    }

    /// Record a change of an epic in the history, under whoever made it.
    pub fn work_epic_event(&self, num: i64, actor: &str, actor_kind: &str, kind: &str, body: &str, now_ms: i64) -> Result<(), StoreError> {
        self.work_event_add(&super::work_board::WorkEvent {
            work_id: events_id(num),
            at: now_ms,
            actor: actor.to_string(),
            actor_kind: actor_kind.to_string(),
            kind: kind.to_string(),
            body: body.to_string(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "work_epics_tests.rs"]
mod tests;
