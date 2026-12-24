// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Gates as data (the Factory MuxAPI spec §2): what an agent
//! recorded about one gate of one task, and who watches a board's factory.
//!
//! Today the Factory pane draws a gate that is only a rule (a look check, a person's word) as "rule only, not
//! tracked", because nothing records whether it was met. A mark is that record: one current row per
//! (board, gate, task), its history kept beside it. The mark says who made it, when, and for a gate that needs
//! a person's own words, the words the machine itself heard (`jekt_quotes`), never words an agent supplied.
//!
//! What a mark is worth is derived on read, never stored: [`effective`] says whether it counts as passed now.
//! A mark that went stale (a new pull request head, a quote older than the gate's window) stays in the table,
//! shown as what it is, and does not count. On a gate that resets on new evidence, a passed mark is undone when the
//! card's evidence hash changes (`work_factory_evidence.rs`).
//!
//! Kept in `db_factory_gate_marks`, `db_factory_gate_history` and `db_factory_watches`, beside the board's
//! other tables (so an older build on the same computer never sees them). The tables are created and migrated
//! by [`super::work_schema`].

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::store::Store;
use super::work_factory_evidence::{current_hash, drop_mark_hash, keep_mark_hash};
use super::StoreError;

/// A quote older than this when the mark was made is shown as stale and does not count (§2.3, per gate).
pub const DEFAULT_QUOTE_WINDOW_SECS: i64 = 24 * 3600;

/// The longest note a mark carries (§2.1).
pub const MAX_NOTE_CHARS: usize = 300;
/// The longest evidence link or path a mark carries.
pub const MAX_EVIDENCE_CHARS: usize = 500;
/// The longest part of a person's quoted words kept on a mark.
pub const MAX_QUOTE_CHARS: usize = 600;

/// What a gate's mark says.
pub mod mark_state {
    pub const PASSED: &str = "passed";
    pub const FAILED: &str = "failed";
}

/// Who may mark a gate (§2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GateWho {
    /// The app computes it (checks, review, the merge queue): nobody marks it.
    Computed,
    /// Any agent that can see the board.
    Agent,
    /// It needs a person's own words, carried by `quote_of`.
    Person,
}

impl GateWho {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "computed" => Some(Self::Computed),
            "agent" => Some(Self::Agent),
            "person" => Some(Self::Person),
            _ => None,
        }
    }
}

/// What undoes a mark (§2.1, §2.3, §2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GateResets {
    NewHead,
    /// The gate takes only a mark given for an evidence hash, and only while the card has it.
    NewEvidence,
    Never,
}

/// One gate's rules, as the graph declares them (§2.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateRule {
    pub id: String,
    /// The stage source the gate follows.
    pub after: String,
    pub who: GateWho,
    pub resets_on: GateResets,
    /// Whether a `passed` mark is what the gate needs (`needs: marks`), as against the app's own count.
    pub needs_marks: bool,
    /// How old a quote may be when the mark is made.
    pub window_secs: i64,
    /// The agents (ids or slugs) that may mark a gate an agent attests; empty: any agent that can see the board.
    pub by: Vec<String>,
}

/// One mark: what was recorded about one gate of one task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateMark {
    pub board: String,
    pub gate: String,
    pub work_id: String,
    /// `passed` or `failed`.
    pub state: String,
    /// The acting agent, never the person.
    pub by: String,
    pub at: i64,
    pub note: String,
    pub evidence: String,
    /// The task's pull request heads when the mark was made, for a gate a new head undoes.
    pub head_key: String,
    /// The person's words as this machine heard them; empty when there is no quote.
    pub quote_person: String,
    pub quote_text: String,
    /// The second the person's header carried, when there is a quote.
    pub quote_at: Option<i64>,
    /// The evidence hash the mark was given for; empty for none.
    pub hash: String,
    /// The card's evidence hash now; empty for none.
    pub card_hash: String,
    /// The drone and graph version whose run made the mark, as a gate's `by` names it; empty for an agent's.
    pub drone: String,
}

/// What a mark is worth now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Counts: the gate is met for this task.
    Passed,
    /// An agent says the person approved; there is no quote of the person's words. Does not count.
    PassedUnattested,
    /// The quote was older than the gate's window when it was made. Does not count.
    PassedStale,
    /// What it was given for changed since (a new head, another evidence hash), or the gate wants a hash and it has
    /// none. Does not count.
    Reset,
    Failed,
}

impl Effect {
    pub fn counts(self) -> bool {
        self == Self::Passed
    }
}

/// Whether two head keys (comma-joined commit ids) name the same commits. A notice may abbreviate a commit, so ids of at
/// least seven characters also match by prefix.
pub fn same_heads(a: &str, b: &str) -> bool {
    a.split(',').count() == b.split(',').count()
        && a.split(',').zip(b.split(',')).all(|(a, b)| a == b || (a.len().min(b.len()) >= 7 && (a.starts_with(b) || b.starts_with(a))))
}

/// What `mark` is worth for a task whose pull request heads are `head_key` now (§2.1 to §2.3).
pub fn effective(mark: &GateMark, rule: &GateRule, head_key: &str) -> Effect {
    if mark.state == mark_state::FAILED {
        return Effect::Failed;
    }
    if rule.resets_on == GateResets::NewHead && !same_heads(&mark.head_key, head_key) {
        return Effect::Reset;
    }
    if rule.resets_on == GateResets::NewEvidence && (mark.hash.is_empty() || mark.hash != mark.card_hash) {
        return Effect::Reset;
    }
    // A drone's pass is that version's: it counts while the gate names it.
    if !mark.drone.is_empty() && !rule.by.contains(&mark.drone) {
        return Effect::Reset;
    }
    if rule.who == GateWho::Person {
        let Some(quote_at) = mark.quote_at.filter(|_| !mark.quote_text.is_empty()) else { return Effect::PassedUnattested };
        if mark.at / 1000 - quote_at > rule.window_secs {
            return Effect::PassedStale;
        }
    }
    Effect::Passed
}

/// A line of a gate's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateEvent {
    pub work_id: String,
    /// `passed`, `failed`, `cleared` or `reset`.
    pub event: String,
    pub by: String,
    pub at: i64,
    pub note: String,
    pub evidence: String,
    pub attested: bool,
}

/// What a caller gives to record a mark.
#[derive(Debug, Clone, Default)]
pub struct NewMark {
    pub board: String,
    pub gate: String,
    pub work_id: String,
    pub state: String,
    pub by: String,
    pub note: String,
    pub evidence: String,
    pub head_key: String,
    pub quote_person: String,
    pub quote_text: String,
    pub quote_at: Option<i64>,
    /// The evidence hash the caller checked, or empty. It has to be the card's hash when the mark is written.
    pub hash: String,
    /// The drone and graph version whose run makes the mark ([`GateMark::drone`]), or empty.
    pub drone: String,
}

/// Where a person's quote first passed a gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteUse {
    pub board: String,
    pub gate: String,
    pub work_id: String,
    /// The heads of the task's pull requests then.
    pub head_key: String,
    /// When (ms).
    pub at: i64,
    /// The task was sent back since.
    pub spent: bool,
}

/// A watch of one board's factory by one agent (§1.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FactoryWatch {
    pub board: String,
    pub agent: String,
    /// The agent's UID when the request proved it: a board's agent list may name it instead of the slug.
    pub agent_uid: String,
    /// Any of `over_limit`, `age_limit`, `gate_failed`, `gate_waiting_over`.
    pub on: Vec<String>,
    /// For `gate_waiting_over`: how long a task may wait.
    pub minutes: Option<i64>,
    /// Delivered as a message that starts a turn, not a note that waits for the next one.
    pub wake: bool,
    pub created_at: i64,
}

fn clip(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

fn row_to_mark(r: &rusqlite::Row) -> rusqlite::Result<GateMark> {
    Ok(GateMark {
        board: r.get("board")?,
        gate: r.get("gate")?,
        work_id: r.get("work_id")?,
        state: r.get("state")?,
        by: r.get("by_agent")?,
        at: r.get("at")?,
        note: r.get("note")?,
        evidence: r.get("evidence")?,
        head_key: r.get("head_key")?,
        quote_person: r.get("quote_person")?,
        quote_text: r.get("quote_text")?,
        quote_at: r.get("quote_at")?,
        hash: r.get("hash")?,
        card_hash: r.get("card_hash")?,
        drone: r.get("drone")?,
    })
}

/// The marks, each with the hash it was given for, the drone whose run made it and the hash its card has now. What
/// was kept for an earlier mark (an older build replaced it) does not join.
const MARKS: &str = "SELECT m.board, m.gate, m.work_id, m.state, m.by_agent, m.at, m.note, m.evidence, m.head_key, m.quote_person,
       m.quote_text, m.quote_at, IFNULL(h.hash, '') AS hash, IFNULL(c.hash, '') AS card_hash, IFNULL(h.drone, '') AS drone
  FROM db_factory_gate_marks m
  LEFT JOIN db_factory_mark_hashes h ON h.board = m.board AND h.gate = m.gate AND h.work_id = m.work_id AND h.mark_at = m.at
  LEFT JOIN db_factory_evidence c ON c.work_id = m.work_id";

impl Store {
    /// Record a mark: replaces the task's current mark for the gate and adds a line to the history.
    /// `m.state` is `passed` or `failed`; the caller checked the gate, the task and any quote.
    pub fn factory_gate_mark(&self, m: &NewMark, now_ms: i64) -> Result<GateMark, StoreError> {
        let mark = GateMark {
            board: m.board.clone(),
            gate: m.gate.clone(),
            work_id: m.work_id.clone(),
            state: m.state.clone(),
            by: m.by.clone(),
            at: now_ms,
            note: clip(&m.note, MAX_NOTE_CHARS),
            evidence: clip(&m.evidence, MAX_EVIDENCE_CHARS),
            head_key: m.head_key.clone(),
            quote_person: clip(&m.quote_person, 80),
            quote_text: clip(&m.quote_text, MAX_QUOTE_CHARS),
            quote_at: m.quote_at.filter(|_| !m.quote_text.trim().is_empty()),
            hash: m.hash.clone(),
            card_hash: String::new(),
            drone: m.drone.clone(),
        };
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let card_hash = current_hash(&tx, &mark.work_id)?;
        if !mark.hash.is_empty() && mark.hash != card_hash {
            return Err(StoreError::Conflict("the card's evidence hash changed since it was checked".into()));
        }
        tx.execute(
            "INSERT INTO db_factory_gate_marks (board, gate, work_id, state, by_agent, at, note, evidence, head_key, quote_person, quote_text, quote_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(board, gate, work_id) DO UPDATE SET
                 state = excluded.state, by_agent = excluded.by_agent, at = excluded.at, note = excluded.note,
                 evidence = excluded.evidence, head_key = excluded.head_key, quote_person = excluded.quote_person,
                 quote_text = excluded.quote_text, quote_at = excluded.quote_at",
            params![
                mark.board, mark.gate, mark.work_id, mark.state, mark.by, mark.at, mark.note, mark.evidence, mark.head_key,
                mark.quote_person, mark.quote_text, mark.quote_at
            ],
        )?;
        keep_mark_hash(&tx, &mark)?;
        tx.execute(
            "INSERT INTO db_factory_gate_history (board, gate, work_id, event, by_agent, at, note, evidence, attested)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![mark.board, mark.gate, mark.work_id, mark.state, mark.by, mark.at, mark.note, mark.evidence, mark.quote_at.is_some()],
        )?;
        tx.commit()?;
        Ok(GateMark { card_hash, ..mark })
    }

    /// Tie the person's words of a passing mark to its gate, task and heads. `None` when they were free (now tied) or the
    /// mark has no quote; else where they first passed. Kept when the mark is cleared or reset.
    pub fn factory_quote_use(&self, m: &NewMark, now_ms: i64) -> Result<Option<QuoteUse>, StoreError> {
        let Some(quote_at) = m.quote_at.filter(|_| !m.quote_text.trim().is_empty()) else { return Ok(None) };
        let (person, text) = (clip(&m.quote_person, 80), clip(&m.quote_text, MAX_QUOTE_CHARS));
        let conn = self.conn().lock().unwrap();
        let fresh = conn.execute(
            "INSERT OR IGNORE INTO db_factory_quote_uses (quote_person, quote_at, quote_text, board, gate, work_id, at, head_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![person, quote_at, text, m.board, m.gate, m.work_id, now_ms, m.head_key],
        )?;
        if fresh > 0 {
            return Ok(None);
        }
        let first = conn.query_row(
            "SELECT board, gate, work_id, head_key, at, spent FROM db_factory_quote_uses
              WHERE quote_person = ?1 AND quote_at = ?2 AND quote_text = ?3",
            params![person, quote_at, text],
            |r| {
                Ok(QuoteUse { board: r.get(0)?, gate: r.get(1)?, work_id: r.get(2)?, head_key: r.get(3)?, at: r.get(4)?, spent: r.get::<_, i64>(5)? != 0 })
            },
        )?;
        Ok(Some(first))
    }

    /// Return a task's gate to `waiting`. Whether there was a mark to clear.
    pub fn factory_gate_clear(&self, board: &str, gate: &str, work_id: &str, by: &str, now_ms: i64) -> Result<bool, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let n = tx.execute("DELETE FROM db_factory_gate_marks WHERE board = ?1 AND gate = ?2 AND work_id = ?3", params![board, gate, work_id])?;
        if n > 0 {
            drop_mark_hash(&tx, board, gate, work_id)?;
            tx.execute(
                "INSERT INTO db_factory_gate_history (board, gate, work_id, event, by_agent, at, note, evidence, attested)
                 VALUES (?1, ?2, ?3, 'cleared', ?4, ?5, '', '', 0)",
                params![board, gate, work_id, by, now_ms],
            )?;
        }
        tx.commit()?;
        Ok(n > 0)
    }

    /// A task was sent back: every mark on it is undone (§2.1). Returns how many were.
    pub fn factory_gate_reset_task(&self, work_id: &str, now_ms: i64) -> Result<usize, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("UPDATE db_factory_quote_uses SET spent = 1 WHERE work_id = ?1", params![work_id])?;
        // A run started before the send-back judged what was sent back: it marks nothing more, and stays counted.
        tx.execute("UPDATE db_factory_gate_runs SET spent = 1 WHERE work_id = ?1", params![work_id])?;
        let gone: Vec<(String, String)> = {
            let mut stmt = tx.prepare("SELECT board, gate FROM db_factory_gate_marks WHERE work_id = ?1")?;
            let rows = stmt.query_map(params![work_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        if gone.is_empty() {
            tx.commit()?;
            return Ok(0);
        }
        tx.execute("DELETE FROM db_factory_gate_marks WHERE work_id = ?1", params![work_id])?;
        tx.execute("DELETE FROM db_factory_mark_hashes WHERE work_id = ?1", params![work_id])?;
        for (board, gate) in &gone {
            tx.execute(
                "INSERT INTO db_factory_gate_history (board, gate, work_id, event, by_agent, at, note, evidence, attested)
                 VALUES (?1, ?2, ?3, 'reset', '', ?4, 'the task was sent back', '', 0)",
                params![board, gate, work_id, now_ms],
            )?;
        }
        tx.commit()?;
        Ok(gone.len())
    }

    /// A task was sent back (`moved`): its marks are undone (2.1). A failure to do so is logged and never fails the send-back:
    /// the marks of a task that moved on are only ever shown as what they are.
    pub(crate) fn factory_gates_undone_by_send_back(&self, work_id: &str, moved: bool, now_ms: i64) {
        if !moved {
            return;
        }
        if let Err(e) = self.factory_gate_reset_task(work_id, now_ms) {
            tracing::warn!(task = %work_id, "gate marks not reset on send-back: {e}");
        }
    }

    /// The current marks of one board, or of every board when `board` is `None`; of one gate when `gate` is given.
    pub fn factory_gate_marks(&self, board: Option<&str>, gate: Option<&str>) -> Result<Vec<GateMark>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = format!("{MARKS} WHERE (?1 IS NULL OR m.board = ?1) AND (?2 IS NULL OR m.gate = ?2) ORDER BY m.at DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![board, gate], row_to_mark)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The current mark of one task at one gate.
    pub fn factory_gate_mark_get(&self, board: &str, gate: &str, work_id: &str) -> Result<Option<GateMark>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = format!("{MARKS} WHERE m.board = ?1 AND m.gate = ?2 AND m.work_id = ?3");
        Ok(conn.query_row(&sql, params![board, gate, work_id], row_to_mark).optional()?)
    }

    /// The newest lines of a gate's history, newest first.
    pub fn factory_gate_history(&self, board: &str, gate: &str, limit: usize) -> Result<Vec<GateEvent>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT work_id, event, by_agent, at, note, evidence, attested FROM db_factory_gate_history
              WHERE board = ?1 AND gate = ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![board, gate, limit as i64], |r| {
            Ok(GateEvent {
                work_id: r.get(0)?,
                event: r.get(1)?,
                by: r.get(2)?,
                at: r.get(3)?,
                note: r.get(4)?,
                evidence: r.get(5)?,
                attested: r.get::<_, i64>(6)? != 0,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Drop the marks of tasks no longer in the queue (the Kanban's own prune calls this). Their history stays.
    pub fn factory_gates_prune(&self) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        for side in ["db_factory_mark_hashes", "db_factory_evidence", "db_factory_gate_runs"] {
            conn.execute(&format!("DELETE FROM {side} WHERE work_id NOT IN (SELECT id FROM db_work_queue)"), [])?;
        }
        Ok(conn.execute("DELETE FROM db_factory_gate_marks WHERE work_id NOT IN (SELECT id FROM db_work_queue)", [])?)
    }

    /// Watch `board`: replaces this agent's watch of it.
    pub fn factory_watch_set(&self, w: &FactoryWatch) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_factory_watches (board, agent, agent_uid, on_events, minutes, wake, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(board, agent) DO UPDATE SET agent_uid = excluded.agent_uid, on_events = excluded.on_events,
                 minutes = excluded.minutes, wake = excluded.wake",
            params![w.board, w.agent, w.agent_uid, w.on.join(","), w.minutes, w.wake, w.created_at],
        )?;
        Ok(())
    }

    /// Stop this agent's watch of `board`. Whether there was one.
    pub fn factory_watch_remove(&self, board: &str, agent: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("DELETE FROM db_factory_watches WHERE board = ?1 AND agent = ?2", params![board, agent])? > 0)
    }

    /// The watches of `board`.
    pub fn factory_watches(&self, board: &str) -> Result<Vec<FactoryWatch>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT board, agent, agent_uid, on_events, minutes, wake, created_at FROM db_factory_watches WHERE board = ?1 ORDER BY agent")?;
        let rows = stmt.query_map(params![board], |r| {
            let on: String = r.get(3)?;
            Ok(FactoryWatch {
                board: r.get(0)?,
                agent: r.get(1)?,
                agent_uid: r.get(2)?,
                on: on.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect(),
                minutes: r.get(4)?,
                wake: r.get::<_, i64>(5)? != 0,
                created_at: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
#[path = "work_factory_gates_tests.rs"]
mod tests;
