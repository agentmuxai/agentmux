// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Part of S6: the Vault switch and the time an agent was last turned off are rows that name the agent by its id
//! (`storage/vault_agent_off.rs`), so they move with the id. What was off stays off, and an "Always" given before the
//! agent was turned off stays ended.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::home::{fold, table_exists};

/// The two tables: `(agent, entry_id, at)`, one row per `(agent, entry_id)`.
const TABLES: [&str; 2] = ["db_vault_agent_off", "db_vault_yes_ended"];

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Row {
    pub db: String,
    table: String,
    /// The name as stored.
    agent: String,
    entry_id: String,
    at: i64,
    /// The time of the row the new id already had for this entry, if it had one.
    new_at: Option<i64>,
}

fn time_of(c: &Connection, table: &str, agent: &str, entry_id: &str) -> rusqlite::Result<Option<i64>> {
    c.query_row(&format!("SELECT at FROM {table} WHERE agent = ?1 AND entry_id = ?2"), [agent, entry_id], |r| r.get(0)).optional()
}

/// Writes the row, keeping the later time when there is one already.
fn keep_later(c: &Connection, table: &str, agent: &str, entry_id: &str, at: i64) -> rusqlite::Result<()> {
    let sql = format!("INSERT INTO {table} (agent, entry_id, at) VALUES (?1, ?2, ?3) ON CONFLICT (agent, entry_id) DO UPDATE SET at = MAX(at, excluded.at)");
    c.execute(&sql, params![agent, entry_id, at]).map(|_| ())
}

/// The rows of `db` under `old`, with what `new` already has.
pub(super) fn rows(c: &Connection, db: &str, old: &str, new: &str) -> rusqlite::Result<Vec<Row>> {
    let mut out = Vec::new();
    for table in TABLES.iter().filter(|t| table_exists(c, t)) {
        let mut stmt = c.prepare(&format!("SELECT agent, entry_id, at FROM {table} WHERE agent = ?1 COLLATE NOCASE"))?;
        let found: Vec<(String, String, i64)> = stmt.query_map([old], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        for (agent, entry_id, at) in found {
            let new_at = time_of(c, table, &fold(new), &entry_id)?;
            out.push(Row { db: db.to_string(), table: table.to_string(), agent, entry_id, at, new_at });
        }
    }
    Ok(out)
}

/// Moves one row to `new`. Returns how many rows moved: none when it already had.
pub(super) fn apply(c: &Connection, row: &Row, new: &str) -> rusqlite::Result<usize> {
    let gone = c.execute(&format!("DELETE FROM {} WHERE agent = ?1 AND entry_id = ?2", row.table), [&row.agent, &row.entry_id])?;
    if gone > 0 {
        keep_later(c, &row.table, &fold(new), &row.entry_id, row.at)?;
    }
    Ok(gone)
}

/// Moves one row back. A later turn-off under the new id goes back with it: undoing a rename never turns an agent on.
pub(super) fn undo(c: &Connection, row: &Row, new: &str) -> rusqlite::Result<()> {
    let new = fold(new);
    let applied = row.new_at.map_or(row.at, |t| t.max(row.at));
    let now = time_of(c, &row.table, &new, &row.entry_id)?;
    keep_later(c, &row.table, &row.agent, &row.entry_id, now.filter(|t| *t > applied).unwrap_or(row.at))?;
    match row.new_at {
        None => c.execute(&format!("DELETE FROM {} WHERE agent = ?1 AND entry_id = ?2", row.table), [&new, &row.entry_id])?,
        Some(before) => c.execute(
            &format!("UPDATE {} SET at = ?1 WHERE agent = ?2 AND entry_id = ?3 AND at = ?4", row.table),
            params![before, new, row.entry_id, applied],
        )?,
    };
    Ok(())
}
