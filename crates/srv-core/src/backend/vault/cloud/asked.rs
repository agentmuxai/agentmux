// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What the person asked of a Vault's cloud copy, and how the last run for it ended: what the sync loop goes by and
//! what the pane says. Nothing here opens a copy or says anything about what is in it.

use rusqlite::{params, Connection, OptionalExtension};

use super::run::Outcome;

/// How soon a run that was asked for once, and could not be made yet, is made again.
const AGAIN_MS: i64 = 15_000;
/// How often a copy that is kept is looked at.
const KEPT_MS: i64 = 60_000;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_vault_cloud_asked (\
    vault_id TEXT PRIMARY KEY, keep INTEGER NOT NULL DEFAULT 0, once INTEGER NOT NULL DEFAULT 0, \
    outcome TEXT NOT NULL DEFAULT '', detail TEXT NOT NULL DEFAULT '', left_out INTEGER NOT NULL DEFAULT 0, \
    ran_at INTEGER NOT NULL DEFAULT 0, saved_at INTEGER NOT NULL DEFAULT 0)";

/// One Vault's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub vault_id: String,
    /// The copy is to be kept as the Vault changes.
    pub keep: bool,
    /// One run is still owed.
    pub once: bool,
    /// How the last run ended ([`Outcome::code`], or a word of the caller's); empty before the first.
    pub outcome: String,
    /// The service's short code for a refusal, or which limit a Vault does not fit.
    pub detail: String,
    /// Entries the last saved copy left out because they could not be opened.
    pub left_out: usize,
    pub ran_at: i64,
    /// When the copy last held what this computer had.
    pub saved_at: i64,
}

impl Asked {
    /// Whether the loop should make a run now.
    pub fn due(&self, now_ms: i64) -> bool {
        let every = match (self.once, self.keep) {
            (true, _) => AGAIN_MS,
            (false, true) => KEPT_MS,
            (false, false) => return false,
        };
        // A clock put back does not put the next run off.
        self.ran_at == 0 || now_ms < self.ran_at || now_ms - self.ran_at >= every
    }
}

fn db(e: rusqlite::Error) -> String {
    format!("the record of the cloud copies: {e}")
}

fn init(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(SCHEMA).map_err(db)
}

/// Whether anything was ever asked here: a reader makes no table on an install that uses none.
fn any_table(conn: &Connection) -> Result<bool, String> {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'db_vault_cloud_asked')", [], |r| r.get(0)).map_err(db)
}

/// The person asked for one run of `vault_id`, or with `keep` for its copy to be kept from now on. It is made at the
/// loop's next look.
pub fn ask(conn: &Connection, vault_id: &str, keep: bool) -> Result<(), String> {
    init(conn)?;
    conn.execute(
        "INSERT INTO db_vault_cloud_asked (vault_id, keep, once) VALUES (?1, ?2, 1) \
         ON CONFLICT (vault_id) DO UPDATE SET keep = MAX(keep, ?2), once = 1, ran_at = 0",
        params![vault_id, keep],
    )
    .map(drop)
    .map_err(db)
}

/// No further run is made for `vault_id`. What the last one ended with stays.
pub fn stop(conn: &Connection, vault_id: &str) -> Result<(), String> {
    if !any_table(conn)? {
        return Ok(());
    }
    conn.execute("UPDATE db_vault_cloud_asked SET keep = 0, once = 0 WHERE vault_id = ?1", params![vault_id]).map(drop).map_err(db)
}

/// The line of `vault_id` goes.
pub fn remove(conn: &Connection, vault_id: &str) -> Result<(), String> {
    if !any_table(conn)? {
        return Ok(());
    }
    conn.execute("DELETE FROM db_vault_cloud_asked WHERE vault_id = ?1", params![vault_id]).map(drop).map_err(db)
}

fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Asked> {
    Ok(Asked {
        vault_id: r.get(0)?,
        keep: r.get(1)?,
        once: r.get(2)?,
        outcome: r.get(3)?,
        detail: r.get(4)?,
        left_out: r.get::<_, i64>(5)? as usize,
        ran_at: r.get(6)?,
        saved_at: r.get(7)?,
    })
}

const COLUMNS: &str = "vault_id, keep, once, outcome, detail, left_out, ran_at, saved_at";

pub fn get(conn: &Connection, vault_id: &str) -> Result<Option<Asked>, String> {
    if !any_table(conn)? {
        return Ok(None);
    }
    let sql = format!("SELECT {COLUMNS} FROM db_vault_cloud_asked WHERE vault_id = ?1");
    conn.query_row(&sql, params![vault_id], read).optional().map_err(db)
}

pub fn list(conn: &Connection) -> Result<Vec<Asked>, String> {
    if !any_table(conn)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM db_vault_cloud_asked ORDER BY vault_id")).map_err(db)?;
    let rows = stmt.query_map([], read).map_err(db)?;
    rows.collect::<Result<_, _>>().map_err(db)
}

/// Notes how a run for `vault_id` ended. A run asked for once stays owed while it could not be made yet.
pub fn ran(conn: &Connection, vault_id: &str, outcome: &Outcome, now_ms: i64) -> Result<(), String> {
    let (detail, left_out) = match outcome {
        Outcome::Saved { left_out, .. } => (String::new(), *left_out),
        Outcome::Refused(code) => (code.clone(), 0),
        Outcome::TooLarge(what) => (format!("{what:?}").to_lowercase(), 0),
        _ => (String::new(), 0),
    };
    let owed = matches!(outcome, Outcome::Waiting | Outcome::Held);
    let saved = matches!(outcome, Outcome::Saved { .. });
    conn.execute(
        "UPDATE db_vault_cloud_asked SET outcome = ?2, detail = ?3, left_out = ?4, ran_at = ?5, once = once AND ?6, \
         saved_at = CASE WHEN ?7 THEN ?5 ELSE saved_at END WHERE vault_id = ?1",
        params![vault_id, outcome.code(), detail, left_out as i64, now_ms, owed, saved],
    )
    .map(drop)
    .map_err(db)
}

/// Notes a run that was not made, or broke, under the caller's word for why. One asked for once is not tried again.
pub fn not_run(conn: &Connection, vault_id: &str, why: &str, now_ms: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE db_vault_cloud_asked SET outcome = ?2, detail = '', left_out = 0, ran_at = ?3, once = 0 WHERE vault_id = ?1",
        params![vault_id, why, now_ms],
    )
    .map(drop)
    .map_err(db)
}

#[cfg(test)]
#[path = "asked_tests.rs"]
mod tests;
