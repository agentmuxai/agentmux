// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Row copying between two stores: only rows the destination does not have, never an overwrite.

use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};

/// One row, by column name. Only the columns both stores' tables have.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub cols: Vec<String>,
    pub vals: Vec<Value>,
}

impl Row {
    pub(super) fn text(&self, col: &str) -> String {
        match self.cols.iter().position(|c| c == col).map(|i| &self.vals[i]) {
            Some(Value::Text(t)) => t.clone(),
            Some(Value::Integer(i)) => i.to_string(),
            _ => String::new(),
        }
    }

    pub(super) fn int(&self, col: &str) -> i64 {
        match self.cols.iter().position(|c| c == col).map(|i| &self.vals[i]) {
            Some(Value::Integer(i)) => *i,
            _ => 0,
        }
    }

    pub(super) fn set(&mut self, col: &str, value: Value) {
        if let Some(i) = self.cols.iter().position(|c| c == col) {
            self.vals[i] = value;
        }
    }

    pub(super) fn blob(&self, col: &str) -> Vec<u8> {
        match self.cols.iter().position(|c| c == col).map(|i| &self.vals[i]) {
            Some(Value::Blob(b)) => b.clone(),
            _ => Vec::new(),
        }
    }
}

pub(super) fn quote_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub(super) fn table_cols(c: &Connection, table: &str) -> Vec<String> {
    let Ok(mut stmt) = c.prepare(&format!("PRAGMA table_info({})", quote_ident(table))) else { return Vec::new() };
    stmt.query_map([], |r| r.get::<_, String>(1)).map(|rows| rows.flatten().collect()).unwrap_or_default()
}

/// Whether `table` exists in both stores and each holds every column of `key`.
pub(super) fn both_have(src: &Connection, dst: &Connection, table: &str, key: &[&str]) -> bool {
    let (s, d) = (table_cols(src, table), table_cols(dst, table));
    !s.is_empty() && !d.is_empty() && key.iter().all(|k| s.iter().any(|c| c.as_str() == *k) && d.iter().any(|c| c.as_str() == *k))
}

/// The rows of `table` in `src` (matching `filter`, a WHERE clause over the table) that `dst` has no row for,
/// and how many `dst` already had. Empty when either store lacks the table.
pub(super) fn missing_rows(src: &Connection, dst: &Connection, table: &str, key: &[&str], filter: &str) -> (Vec<Row>, usize) {
    if !both_have(src, dst, table, key) {
        return (Vec::new(), 0);
    }
    let (sc, dc) = (table_cols(src, table), table_cols(dst, table));
    let cols: Vec<String> = dc.into_iter().filter(|c| sc.contains(c)).collect();
    let list = cols.iter().map(|c| quote_ident(c)).collect::<Vec<_>>().join(", ");
    let sql = format!("SELECT {list} FROM {} WHERE {filter}", quote_ident(table));
    let n = cols.len();
    let all: Vec<Vec<Value>> = src
        .prepare(&sql)
        .and_then(|mut s| {
            s.query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<_>>>())
                .map(|it| it.flatten().collect())
        })
        .unwrap_or_default();
    let where_key = key.iter().enumerate().map(|(i, k)| format!("{} = ?{}", quote_ident(k), i + 1)).collect::<Vec<_>>().join(" AND ");
    let exists = format!("SELECT 1 FROM {} WHERE {where_key}", quote_ident(table));
    let (mut missing, mut present) = (Vec::new(), 0usize);
    for vals in all {
        let row = Row { cols: cols.clone(), vals };
        let key_vals: Vec<Value> = key.iter().map(|k| row.vals[row.cols.iter().position(|c| c.as_str() == *k).unwrap_or(0)].clone()).collect();
        if dst.query_row(&exists, params_from_iter(key_vals.iter()), |_| Ok(())).is_ok() {
            present += 1;
        } else {
            missing.push(row);
        }
    }
    (missing, present)
}

pub(super) fn insert(dst: &Connection, table: &str, row: &Row) -> rusqlite::Result<usize> {
    let list = row.cols.iter().map(|c| quote_ident(c)).collect::<Vec<_>>().join(", ");
    let marks = (1..=row.cols.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
    dst.execute(&format!("INSERT INTO {} ({list}) VALUES ({marks})", quote_ident(table)), params_from_iter(row.vals.iter()))
}

/// Run `body` as a unit: its writes stay only when it returns `Ok`.
pub(super) fn atomically<T>(dst: &Connection, body: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    dst.execute_batch("SAVEPOINT channel_import_row").map_err(|e| e.to_string())?;
    match body() {
        Ok(v) => {
            match dst.execute_batch("RELEASE channel_import_row") {
                Ok(()) => Ok(v),
                Err(e) => {
                    if dst.execute_batch("ROLLBACK TO channel_import_row; RELEASE channel_import_row").is_err() {
                        let _ = dst.execute_batch("ROLLBACK");
                    }
                    Err(e.to_string())
                }
            }
        }
        Err(e) => {
            let _ = dst.execute_batch("ROLLBACK TO channel_import_row; RELEASE channel_import_row");
            Err(e)
        }
    }
}

const LEDGER: &str = "CREATE TABLE IF NOT EXISTS db_channel_imports (
    kind         TEXT NOT NULL,
    row_id       TEXT NOT NULL,
    from_channel TEXT NOT NULL,
    at_ms        INTEGER NOT NULL,
    PRIMARY KEY (kind, row_id, from_channel)
)";

/// Whether the agent `id` was copied into this `objects.db` from another channel. It keeps its id, so what is named after the
/// id outside the database (its container and volumes, one Docker per machine) is also the original agent's. A ledger that
/// can't be read counts as yes: keeping storage loses nothing.
pub fn agent_was_imported(objects: &Connection, id: &str) -> bool {
    let has_ledger = objects
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'db_channel_imports'", [], |r| r.get::<_, i64>(0));
    match has_ledger {
        Ok(0) => false,
        Ok(_) => objects
            .query_row("SELECT COUNT(*) FROM db_channel_imports WHERE kind = 'agent' AND row_id = ?1", [id], |r| r.get::<_, i64>(0))
            .map_or(true, |n| n > 0),
        Err(_) => true,
    }
}

/// Test-only: notes the agent `id` as copied here from `from`, as an import does.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn record_agent_import(dst: &Connection, id: &str, from: &str) -> Result<(), String> {
    record_import(dst, "agent", id, from, 0)
}

/// Record that a copied row came from `from`: the row itself is not changed, and the two sides stay independent.
pub(super) fn record_import(dst: &Connection, kind: &str, row_id: &str, from: &str, at_ms: i64) -> Result<(), String> {
    dst.execute_batch(LEDGER).map_err(|e| e.to_string())?;
    dst.execute(
        "INSERT OR IGNORE INTO db_channel_imports (kind, row_id, from_channel, at_ms) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![kind, row_id, from, at_ms],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}
