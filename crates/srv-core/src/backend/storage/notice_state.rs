// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person has done with each notice (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §6): a notice is a
//! thing the window finds true now, and this keeps three facts per kind of notice, so what was handled does not come back.
//!
//! - `told`: the subjects (entry ids, say) the person has been told about, so only a notice with a subject not in it is new
//!   and can announce itself.
//! - `dismissed`: the subjects the person dismissed. They are never raised again; a subject that was not there when it was
//!   dismissed raises a new notice.
//! - a snooze: until a time, or until the next version of the app.
//!
//! Subjects are ids and labels-free: never a value, never a secret. The table is created on first use with no schema version
//! bump (like `db_notification_history`): additive, and an older build ignores it.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

/// The most kinds of notice kept, and the most subjects kept in one set (the oldest go first), so a sender cannot grow the table.
const MAX_KEYS: i64 = 64;
const MAX_SUBJECTS: usize = 2000;
const MAX_KEY: usize = 128;
const MAX_SUBJECT: usize = 128;
const MAX_VERSION: usize = 64;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_notice_state (
        key             TEXT PRIMARY KEY,
        told            TEXT NOT NULL DEFAULT '[]',
        dismissed       TEXT NOT NULL DEFAULT '[]',
        snooze_until_ms INTEGER NOT NULL DEFAULT 0,
        snooze_version  TEXT NOT NULL DEFAULT '',
        updated_ms      INTEGER NOT NULL
    );";

/// What is kept for one kind of notice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticeState {
    pub key: String,
    pub told: Vec<String>,
    pub dismissed: Vec<String>,
    /// Hidden until this time (0: no time snooze).
    pub snooze_until_ms: i64,
    /// Hidden while the app is still this version (empty: no version snooze).
    pub snooze_version: String,
}

fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => s[..i].to_string(),
        None => s.to_string(),
    }
}

/// `a` then every subject of `b` that is not in it, each within its limit, at most `MAX_SUBJECTS` (the oldest drop first).
fn union(a: &[String], b: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(a.len() + b.len());
    for s in a.iter().chain(b.iter()) {
        let s = cut(s, MAX_SUBJECT);
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    if out.len() > MAX_SUBJECTS {
        out.drain(..out.len() - MAX_SUBJECTS);
    }
    out
}

fn parse_set(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

fn set_json(set: &[String]) -> String {
    serde_json::to_string(set).unwrap_or_else(|_| "[]".to_string())
}

fn load(conn: &rusqlite::Connection, key: &str) -> Result<NoticeState, StoreError> {
    let found = conn
        .query_row(
            "SELECT told, dismissed, snooze_until_ms, snooze_version FROM db_notice_state WHERE key = ?1",
            params![key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)),
        )
        .optional()?;
    Ok(match found {
        Some((told, dismissed, snooze_until_ms, snooze_version)) => {
            NoticeState { key: key.to_string(), told: parse_set(&told), dismissed: parse_set(&dismissed), snooze_until_ms, snooze_version }
        }
        None => NoticeState { key: key.to_string(), ..Default::default() },
    })
}

fn save(conn: &rusqlite::Connection, s: &NoticeState, now_ms: i64) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR REPLACE INTO db_notice_state (key, told, dismissed, snooze_until_ms, snooze_version, updated_ms) VALUES (?1,?2,?3,?4,?5,?6)",
        params![s.key, set_json(&s.told), set_json(&s.dismissed), s.snooze_until_ms, s.snooze_version, now_ms],
    )?;
    // Past the cap of kinds, the one touched longest ago goes.
    conn.execute(
        "DELETE FROM db_notice_state WHERE key NOT IN (SELECT key FROM db_notice_state ORDER BY updated_ms DESC, key DESC LIMIT ?1)",
        params![MAX_KEYS],
    )?;
    Ok(())
}

impl Store {
    /// What is kept for every kind of notice.
    pub fn notice_list(&self) -> Result<Vec<NoticeState>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut stmt = conn.prepare("SELECT key FROM db_notice_state ORDER BY key")?;
        let keys = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        keys.iter().map(|k| load(&conn, k)).collect()
    }

    /// The person has been told about these subjects. How many of them were not told before.
    pub fn notice_told(&self, key: &str, subjects: &[String], now_ms: i64) -> Result<usize, StoreError> {
        let key = cut(key, MAX_KEY);
        if key.is_empty() {
            return Ok(0);
        }
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut s = load(&conn, &key)?;
        let fresh = subjects.iter().map(|x| cut(x, MAX_SUBJECT)).filter(|x| !x.is_empty() && !s.told.contains(x)).collect::<std::collections::BTreeSet<_>>().len();
        if fresh > 0 {
            s.told = union(&s.told, subjects);
            save(&conn, &s, now_ms)?;
        }
        Ok(fresh)
    }

    /// Hide a notice until `until_ms` (0 for no time) or while the app is still `version` (empty for none).
    pub fn notice_snooze(&self, key: &str, until_ms: i64, version: &str, now_ms: i64) -> Result<(), StoreError> {
        let key = cut(key, MAX_KEY);
        if key.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut s = load(&conn, &key)?;
        s.snooze_until_ms = until_ms.max(0);
        s.snooze_version = cut(version, MAX_VERSION);
        save(&conn, &s, now_ms)
    }

    /// Never raise these subjects again. They count as told, and a snooze is over: what is left is new subjects only.
    pub fn notice_dismiss(&self, key: &str, subjects: &[String], now_ms: i64) -> Result<(), StoreError> {
        let key = cut(key, MAX_KEY);
        if key.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let mut s = load(&conn, &key)?;
        s.dismissed = union(&s.dismissed, subjects);
        s.told = union(&s.told, subjects);
        s.snooze_until_ms = 0;
        s.snooze_version = String::new();
        save(&conn, &s, now_ms)
    }
}

#[cfg(test)]
#[path = "notice_state_tests.rs"]
mod tests;
