// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The history layer: what a history dream understood of an agent's conversations, kept apart from the record it read
//! (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §5.4, build step 4). It lives in srv's store, not
//! in the memory folder, so an agent does not read it at every start.
//!
//! - **Topics** name a thread of work, with a one-line description and when it last came up: an index per agent.
//! - **Entries** are a `decision`, an `outcome`, an `open_question` or a `fact`, each one or two sentences, with a source
//!   range (a session id and the first and last message position in the condensed record) and a literal quote that srv
//!   verified before the entry was recorded (`memory::history_links`).
//! - **Versions.** The layer is append-and-version: an entry is replaced by a new version of the same id, never edited in
//!   place, and every version stays to be shown. The current version is the newest one that was not undone.
//! - **Undo.** A pass is undone as a whole: its rows are marked undone, so each entry it changed shows its earlier version
//!   again and each entry it created is gone from the current view. Nothing is deleted.
//!
//! This table holds only what the layer wrote. The record is read through its read-only handle and is never written here.
//! Created with the record of Dreams in the always-global identity store, on every open, with no schema version bump.

use rusqlite::params;

use super::store::Store;
use super::StoreError;

/// The kinds of entry.
pub mod kind {
    pub const DECISION: &str = "decision";
    pub const OUTCOME: &str = "outcome";
    pub const OPEN_QUESTION: &str = "open_question";
    pub const FACT: &str = "fact";
    pub const ALL: [&str; 4] = [DECISION, OUTCOME, OPEN_QUESTION, FACT];
}

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_history_topics (
        agent_id     TEXT NOT NULL,
        id           TEXT NOT NULL,
        name         TEXT NOT NULL,
        description  TEXT NOT NULL DEFAULT '',
        last_seen_ms INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (agent_id, id)
    );
    CREATE TABLE IF NOT EXISTS db_history_entries (
        agent_id      TEXT NOT NULL,
        id            TEXT NOT NULL,
        version       INTEGER NOT NULL,
        topic_id      TEXT NOT NULL DEFAULT '',
        kind          TEXT NOT NULL CHECK (kind IN ('decision', 'outcome', 'open_question', 'fact')),
        text          TEXT NOT NULL,
        session_id    TEXT NOT NULL,
        first_pos     INTEGER NOT NULL,
        last_pos      INTEGER NOT NULL,
        quote         TEXT NOT NULL,
        pass_id       TEXT NOT NULL DEFAULT '',
        created_at_ms INTEGER NOT NULL DEFAULT 0,
        undone_at_ms  INTEGER,
        PRIMARY KEY (agent_id, id, version)
    );
    CREATE INDEX IF NOT EXISTS idx_ids_history_entries_topic ON db_history_entries(agent_id, topic_id);
    CREATE INDEX IF NOT EXISTS idx_ids_history_entries_pass ON db_history_entries(pass_id);
    CREATE TABLE IF NOT EXISTS db_history_reads (
        agent_id          TEXT NOT NULL,
        session_id        TEXT NOT NULL,
        from_ms           INTEGER NOT NULL,
        to_ms             INTEGER NOT NULL,
        pass_id           TEXT NOT NULL,
        outcome           TEXT NOT NULL,
        entries           INTEGER NOT NULL DEFAULT 0,
        dropped           INTEGER NOT NULL DEFAULT 0,
        input_tokens      INTEGER NOT NULL DEFAULT 0,
        output_tokens     INTEGER NOT NULL DEFAULT 0,
        cost_micro_usd    INTEGER,
        model             TEXT NOT NULL DEFAULT '',
        note              TEXT NOT NULL DEFAULT '',
        at_ms             INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (agent_id, session_id, from_ms, to_ms, pass_id)
    );
    CREATE INDEX IF NOT EXISTS idx_ids_history_reads_pass ON db_history_reads(pass_id);";

pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

/// How a read of one chunk ended: the pass's record of it, and the mark that the chunk need not be read again.
pub mod read_outcome {
    /// The answer was the schema and its kept entries (possibly none) were recorded.
    pub const RECORDED: &str = "recorded";
    /// There was no text in the range: nothing was sent.
    pub const NOTHING: &str = "nothing";
    /// The call failed or the answer was not the schema: read again by a later pass.
    pub const FAILED: &str = "failed";
    /// The route could not take the call: read again by a later pass.
    pub const HELD: &str = "held";
}

/// One chunk of one session read by one pass: what it produced and what it cost.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct ReadRow {
    pub agent_id: String,
    pub session_id: String,
    /// The time range read, `[from_ms, to_ms)`.
    pub from_ms: i64,
    pub to_ms: i64,
    pub pass_id: String,
    pub outcome: String,
    pub entries: i64,
    pub dropped: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// `None` when the price is not known (a person's plan).
    pub cost_micro_usd: Option<i64>,
    pub model: String,
    /// Why it failed or was held, or what the model also said.
    pub note: String,
    pub at_ms: i64,
}

/// A thread of work in an agent's history.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Topic {
    pub agent_id: String,
    pub id: String,
    pub name: String,
    pub description: String,
    pub last_seen_ms: i64,
}

/// One version of an entry.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub agent_id: String,
    /// The entry's own id, the same in every version of it.
    pub id: String,
    /// 1 for the first; `history_entry_put` assigns it.
    pub version: i64,
    pub topic_id: String,
    pub kind: String,
    pub text: String,
    pub session_id: String,
    pub first_pos: i64,
    pub last_pos: i64,
    pub quote: String,
    /// The pass that wrote this version.
    pub pass_id: String,
    pub created_at_ms: i64,
    /// When the pass that wrote it was undone, if it was.
    pub undone_at_ms: Option<i64>,
}

const COLUMNS: &str = "agent_id, id, version, topic_id, kind, text, session_id, first_pos, last_pos, quote, pass_id, created_at_ms, undone_at_ms";

fn entry_of(r: &rusqlite::Row) -> rusqlite::Result<Entry> {
    Ok(Entry {
        agent_id: r.get(0)?,
        id: r.get(1)?,
        version: r.get(2)?,
        topic_id: r.get(3)?,
        kind: r.get(4)?,
        text: r.get(5)?,
        session_id: r.get(6)?,
        first_pos: r.get(7)?,
        last_pos: r.get(8)?,
        quote: r.get(9)?,
        pass_id: r.get(10)?,
        created_at_ms: r.get(11)?,
        undone_at_ms: r.get(12)?,
    })
}

/// A `%query%` pattern for a case-insensitive substring search, with the query's own `%`, `_` and `\` quoted.
fn contains_pattern(query: &str) -> String {
    let escaped = query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{escaped}%")
}

/// The current entries of one agent that hold `query`, and the topics it belongs to: what an agent may find in its own
/// history layer (SPEC_DREAMS_V2 §5.7). `kind` and `topic` narrow it; at most `limit` entries, newest first, plus how many
/// matched in all. Only current versions of entries that were not undone, like [`Store::history_entries`], and only topics
/// that matched by name or description, so the answer can never name another agent's layer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SearchResult {
    pub query: String,
    pub topics: Vec<Topic>,
    pub entries: Vec<Entry>,
    pub total: usize,
}

impl Store {
    /// Write a topic, replacing the name, description and time of one with the same id.
    pub fn history_topic_put(&self, t: &Topic) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_history_topics (agent_id, id, name, description, last_seen_ms) VALUES (?1,?2,?3,?4,?5)",
            params![t.agent_id, t.id, t.name, t.description, t.last_seen_ms],
        )?;
        Ok(())
    }

    /// An agent's topics, the one that came up last first.
    pub fn history_topics(&self, agent_id: &str) -> Result<Vec<Topic>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, id, name, description, last_seen_ms FROM db_history_topics WHERE agent_id = ?1 ORDER BY last_seen_ms DESC, id",
        )?;
        let rows = stmt
            .query_map(params![agent_id], |r| {
                Ok(Topic { agent_id: r.get(0)?, id: r.get(1)?, name: r.get(2)?, description: r.get(3)?, last_seen_ms: r.get(4)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Record a new version of an entry (the first, when the id is new) and return its version number. The version is one more
    /// than any the entry has had, undone ones included, so a number is never used twice. `e.version` and `e.undone_at_ms` are
    /// ignored. A kind outside [`kind::ALL`] is refused by the table.
    pub fn history_entry_put(&self, e: &Entry) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap();
        let version: i64 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM db_history_entries WHERE agent_id = ?1 AND id = ?2",
            params![e.agent_id, e.id],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT INTO db_history_entries (agent_id, id, version, topic_id, kind, text, session_id, first_pos, last_pos, quote, pass_id, created_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![e.agent_id, e.id, version, e.topic_id, e.kind, e.text, e.session_id, e.first_pos, e.last_pos, e.quote, e.pass_id, e.created_at_ms],
        )?;
        Ok(version)
    }

    /// The current entries of an agent, newest first: for each entry its newest version that was not undone. With `topic`,
    /// only that topic's.
    pub fn history_entries(&self, agent_id: &str, topic: Option<&str>) -> Result<Vec<Entry>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM db_history_entries e
             WHERE agent_id = ?1 AND undone_at_ms IS NULL AND (?2 IS NULL OR topic_id = ?2)
               AND version = (SELECT MAX(version) FROM db_history_entries
                              WHERE agent_id = e.agent_id AND id = e.id AND undone_at_ms IS NULL)
             ORDER BY created_at_ms DESC, id"
        ))?;
        let rows = stmt.query_map(params![agent_id, topic], entry_of)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Every version of one entry, the first first, undone ones too: the history the view shows.
    pub fn history_entry_versions(&self, agent_id: &str, id: &str) -> Result<Vec<Entry>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM db_history_entries WHERE agent_id = ?1 AND id = ?2 ORDER BY version"))?;
        let rows = stmt.query_map(params![agent_id, id], entry_of)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The current entries of one agent that hold `query`, and the topics that also hold it (SPEC_DREAMS_V2 §5.7). Only the
    /// caller's own layer is read; `query` is a case-insensitive substring of an entry's text or its topic's name and
    /// description. At most `limit` entries, newest first, and `total` is how many matched in all, so a caller can tell a
    /// full answer from a truncated one. The version and undo rules are `history_entries`'s.
    pub fn history_search(&self, agent_id: &str, query: &str, kind: Option<&str>, topic: Option<&str>, limit: usize) -> Result<SearchResult, StoreError> {
        if query.trim().is_empty() {
            return Ok(SearchResult { query: query.to_string(), topics: Vec::new(), entries: Vec::new(), total: 0 });
        }
        let conn = self.conn.lock().unwrap();
        let pattern = contains_pattern(query);
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM db_history_entries e
             WHERE e.agent_id = ?1 AND e.undone_at_ms IS NULL AND (?2 IS NULL OR e.kind = ?2) AND (?3 IS NULL OR e.topic_id = ?3)
               AND e.version = (SELECT MAX(version) FROM db_history_entries
                                WHERE agent_id = e.agent_id AND id = e.id AND undone_at_ms IS NULL)
               AND (e.text LIKE ?4 ESCAPE '\\'
                    OR EXISTS (SELECT 1 FROM db_history_topics t
                               WHERE t.agent_id = e.agent_id AND t.id = e.topic_id
                                 AND (t.name LIKE ?4 ESCAPE '\\' OR t.description LIKE ?4 ESCAPE '\\')))
             ORDER BY e.created_at_ms DESC, e.id LIMIT ?5"
        ))?;
        let entries = stmt
            .query_map(params![agent_id, kind, topic, pattern, i64::try_from(limit).unwrap_or(i64::MAX)], entry_of)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_history_entries e
             WHERE e.agent_id = ?1 AND e.undone_at_ms IS NULL AND (?2 IS NULL OR e.kind = ?2) AND (?3 IS NULL OR e.topic_id = ?3)
               AND e.version = (SELECT MAX(version) FROM db_history_entries
                                WHERE agent_id = e.agent_id AND id = e.id AND undone_at_ms IS NULL)
               AND (e.text LIKE ?4 ESCAPE '\\'
                    OR EXISTS (SELECT 1 FROM db_history_topics t
                               WHERE t.agent_id = e.agent_id AND t.id = e.topic_id
                                 AND (t.name LIKE ?4 ESCAPE '\\' OR t.description LIKE ?4 ESCAPE '\\')))",
            params![agent_id, kind, topic, pattern],
            |r| r.get(0),
        )?;
        let mut topics_stmt = conn.prepare(
            "SELECT agent_id, id, name, description, last_seen_ms FROM db_history_topics
             WHERE agent_id = ?1 AND (?2 IS NULL OR id = ?2)
               AND (name LIKE ?3 ESCAPE '\\' OR description LIKE ?3 ESCAPE '\\')
             ORDER BY last_seen_ms DESC, id",
        )?;
        let topics = topics_stmt
            .query_map(params![agent_id, topic, pattern], |r| {
                Ok(Topic { agent_id: r.get(0)?, id: r.get(1)?, name: r.get(2)?, description: r.get(3)?, last_seen_ms: r.get(4)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(SearchResult { query: query.to_string(), topics, entries, total: total.max(0) as usize })
    }

    /// Record that a pass read a chunk, replacing an earlier row of the same pass for the same range.
    pub fn history_read_put(&self, r: &ReadRow) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_history_reads
               (agent_id, session_id, from_ms, to_ms, pass_id, outcome, entries, dropped, input_tokens, output_tokens, cost_micro_usd, model, note, at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                r.agent_id, r.session_id, r.from_ms, r.to_ms, r.pass_id, r.outcome, r.entries, r.dropped, r.input_tokens, r.output_tokens,
                r.cost_micro_usd, r.model, r.note, r.at_ms
            ],
        )?;
        Ok(())
    }

    /// The chunks a pass read, in the order they were read.
    pub fn history_reads_of_pass(&self, pass_id: &str) -> Result<Vec<ReadRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, session_id, from_ms, to_ms, pass_id, outcome, entries, dropped, input_tokens, output_tokens, cost_micro_usd, model, note, at_ms
             FROM db_history_reads WHERE pass_id = ?1 ORDER BY at_ms, session_id, from_ms",
        )?;
        let rows = stmt
            .query_map(params![pass_id], |r| {
                Ok(ReadRow {
                    agent_id: r.get(0)?,
                    session_id: r.get(1)?,
                    from_ms: r.get(2)?,
                    to_ms: r.get(3)?,
                    pass_id: r.get(4)?,
                    outcome: r.get(5)?,
                    entries: r.get(6)?,
                    dropped: r.get(7)?,
                    input_tokens: r.get(8)?,
                    output_tokens: r.get(9)?,
                    cost_micro_usd: r.get(10)?,
                    model: r.get(11)?,
                    note: r.get(12)?,
                    at_ms: r.get(13)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The chunks read for an agent, newest first, at most `limit`: what the History view groups into passes.
    pub fn history_reads_of_agent(&self, agent_id: &str, limit: usize) -> Result<Vec<ReadRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, session_id, from_ms, to_ms, pass_id, outcome, entries, dropped, input_tokens, output_tokens, cost_micro_usd, model, note, at_ms
             FROM db_history_reads WHERE agent_id = ?1 ORDER BY at_ms DESC, session_id, from_ms LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![agent_id, limit as i64], |r| {
                Ok(ReadRow {
                    agent_id: r.get(0)?,
                    session_id: r.get(1)?,
                    from_ms: r.get(2)?,
                    to_ms: r.get(3)?,
                    pass_id: r.get(4)?,
                    outcome: r.get(5)?,
                    entries: r.get(6)?,
                    dropped: r.get(7)?,
                    input_tokens: r.get(8)?,
                    output_tokens: r.get(9)?,
                    cost_micro_usd: r.get(10)?,
                    model: r.get(11)?,
                    note: r.get(12)?,
                    at_ms: r.get(13)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Whether any pass has read this exact chunk to an end (recorded, or no text): a chunk that failed or was held is not
    /// done. A session that ended does not change, so a done chunk is not read again; if the route's rate changes the chunk
    /// ranges, a range not seen before is read, and an entry that repeats one already kept is dropped by the answer check.
    pub fn history_chunk_done(&self, agent_id: &str, session_id: &str, from_ms: i64, to_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_history_reads
             WHERE agent_id = ?1 AND session_id = ?2 AND from_ms = ?3 AND to_ms = ?4 AND outcome IN ('recorded', 'nothing')",
            params![agent_id, session_id, from_ms, to_ms],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// The micro-dollars an agent's passes spent since `since_ms`, counting only calls with a known price (the base of the
    /// per-agent daily cap).
    pub fn history_spent_micro_usd_since(&self, agent_id: &str, since_ms: i64) -> Result<u64, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COALESCE(SUM(cost_micro_usd), 0) FROM db_history_reads WHERE agent_id = ?1 AND at_ms >= ?2",
            params![agent_id, since_ms],
            |r| r.get(0),
        )?;
        Ok(n.max(0) as u64)
    }

    /// The same for every agent together (the base of the fleet's nightly cap).
    pub fn history_fleet_spent_micro_usd_since(&self, since_ms: i64) -> Result<u64, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT COALESCE(SUM(cost_micro_usd), 0) FROM db_history_reads WHERE at_ms >= ?1", params![since_ms], |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    /// Undo a pass of one agent: mark every version it wrote as undone at `now_ms`. Returns how many. Nothing is deleted;
    /// an entry the pass changed shows its earlier version again, and one it created is no longer current. Undoing a pass
    /// twice changes nothing. `agent_id` is part of the condition, so a pass id of another agent can't be undone here.
    pub fn history_undo_pass(&self, agent_id: &str, pass_id: &str, now_ms: i64) -> Result<usize, StoreError> {
        if pass_id.is_empty() {
            return Ok(0);
        }
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_history_entries SET undone_at_ms = ?3 WHERE pass_id = ?1 AND agent_id = ?2 AND undone_at_ms IS NULL",
            params![pass_id, agent_id, now_ms],
        )?)
    }

    /// The passes of an agent whose versions are all marked undone: the pass-level undo state for the History view.
    pub fn history_undone_passes(&self, agent_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT pass_id FROM db_history_entries
             WHERE agent_id = ?1 AND pass_id <> ''
             GROUP BY pass_id
             HAVING MIN(undone_at_ms IS NOT NULL) = 1",
        )?;
        let rows = stmt
            .query_map(params![agent_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
#[path = "history_layer_tests.rs"]
mod tests;
