// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The factory record of a board and its ledger of changes
//! (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.1, §3.3).
//!
//! A board gets an optional **factory record**: the template it came from, the graph, the per-stage seat and
//! limits, and the staffing, kept as one JSON document so a template can grow a field without a new column. A
//! board with no row here is an ordinary board and keeps the built-in software flow. Every change a factory goes
//! through is a **change set** in `db_factory_changes`: who, when, what, and enough of the previous state to
//! reverse it. The tables are created by [`super::work_schema`] (versioned, ordered steps).

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::store::Store;
use super::StoreError;

/// The change sets one board's ledger returns at most.
pub const LEDGER_LIMIT: usize = 200;

/// The record of one board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactoryRecord {
    pub board_id: String,
    /// The template id it was made from (`software`), or `custom` for an inline plan.
    pub template: String,
    pub template_version: i64,
    /// The document: stages (seat, limits), graph, staffing, what the factory created.
    pub record: Value,
    /// Goes up with each change.
    pub rev: i64,
    pub created_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One change set of a factory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactoryChange {
    pub id: String,
    pub board_id: String,
    pub at: i64,
    /// An agent's id, or `operator` for the person's own click.
    pub actor: String,
    /// `agent` or `operator`.
    pub actor_kind: String,
    /// `create`, `change`, `retire` or `undo`.
    pub kind: String,
    /// One line for the ledger.
    pub summary: String,
    /// What was applied.
    pub patch: Value,
    /// What was there before, enough to put it back.
    pub previous: Value,
    /// The change set that undid this one, when one did.
    pub undone_by: Option<String>,
}

fn parse(text: String) -> Value {
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn record_of(r: &Row<'_>) -> rusqlite::Result<FactoryRecord> {
    Ok(FactoryRecord {
        board_id: r.get(0)?,
        template: r.get(1)?,
        template_version: r.get(2)?,
        record: parse(r.get(3)?),
        rev: r.get(4)?,
        created_by: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

fn change_of(r: &Row<'_>) -> rusqlite::Result<FactoryChange> {
    Ok(FactoryChange {
        id: r.get(0)?,
        board_id: r.get(1)?,
        at: r.get(2)?,
        actor: r.get(3)?,
        actor_kind: r.get(4)?,
        kind: r.get(5)?,
        summary: r.get(6)?,
        patch: parse(r.get(7)?),
        previous: parse(r.get(8)?),
        undone_by: r.get(9)?,
    })
}

const RECORD_COLUMNS: &str = "board_id, template, template_version, record, rev, created_by, created_at, updated_at";
const CHANGE_COLUMNS: &str = "id, board_id, at, actor, actor_kind, kind, summary, patch, previous, undone_by";

impl Store {
    /// The record of a board, or none when it is an ordinary board.
    pub fn factory_record_get(&self, board_id: &str) -> Result<Option<FactoryRecord>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let found = conn
            .query_row(&format!("SELECT {RECORD_COLUMNS} FROM db_factory_records WHERE board_id = ?1"), params![board_id], record_of)
            .optional()?;
        Ok(found)
    }

    /// Every record, oldest first.
    pub fn factory_records_list(&self) -> Result<Vec<FactoryRecord>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {RECORD_COLUMNS} FROM db_factory_records ORDER BY created_at"))?;
        let rows = stmt.query_map([], record_of)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Write a board's record: a new one, or the whole document of an existing one (its `rev` is the caller's).
    pub fn factory_record_put(&self, rec: &FactoryRecord) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_factory_records (board_id, template, template_version, record, rev, created_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(board_id) DO UPDATE SET template = ?2, template_version = ?3, record = ?4, rev = ?5, updated_at = ?8",
            params![
                rec.board_id,
                rec.template,
                rec.template_version,
                serde_json::to_string(&rec.record).unwrap_or_else(|_| "null".to_string()),
                rec.rev,
                rec.created_by,
                rec.created_at,
                rec.updated_at,
            ],
        )?;
        Ok(())
    }

    /// Drop a board's record, which makes it an ordinary board again (its ledger stays).
    pub fn factory_record_delete(&self, board_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_factory_records WHERE board_id = ?1", params![board_id])?;
        Ok(())
    }

    /// Add a change set to a board's ledger.
    pub fn factory_change_add(&self, c: &FactoryChange) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_factory_changes (id, board_id, at, actor, actor_kind, kind, summary, patch, previous, undone_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                c.id,
                c.board_id,
                c.at,
                c.actor,
                c.actor_kind,
                c.kind,
                c.summary,
                serde_json::to_string(&c.patch).unwrap_or_else(|_| "null".to_string()),
                serde_json::to_string(&c.previous).unwrap_or_else(|_| "null".to_string()),
                c.undone_by,
            ],
        )?;
        Ok(())
    }

    /// A board's change sets, newest first.
    pub fn factory_changes(&self, board_id: &str, limit: usize) -> Result<Vec<FactoryChange>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {CHANGE_COLUMNS} FROM db_factory_changes WHERE board_id = ?1 ORDER BY at DESC, rowid DESC LIMIT ?2"))?;
        let rows = stmt.query_map(params![board_id, limit.min(LEDGER_LIMIT) as i64], change_of)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// One change set of a board.
    pub fn factory_change_get(&self, board_id: &str, id: &str) -> Result<Option<FactoryChange>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let found = conn
            .query_row(&format!("SELECT {CHANGE_COLUMNS} FROM db_factory_changes WHERE board_id = ?1 AND id = ?2"), params![board_id, id], change_of)
            .optional()?;
        Ok(found)
    }

    /// Mark a change set as undone by another.
    pub fn factory_change_mark_undone(&self, board_id: &str, id: &str, by: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_factory_changes SET undone_by = ?3 WHERE board_id = ?1 AND id = ?2", params![board_id, id, by])?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "work_factory_tests.rs"]
mod tests;
