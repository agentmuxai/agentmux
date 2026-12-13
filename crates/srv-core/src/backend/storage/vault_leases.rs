// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The leases an agent holds on Vault entries (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §3 and §5): one row per
//! agent and entry, with the exact sites it may sign in on, when it ends, how many sign-ins a day it allows and how many
//! were used today. The rules (who may hold one, the defaults) are in `backend::vault::leases`; nothing here holds a value.
//!
//! A lease is kept apart from the grants table on purpose: grants travel with a shared Vault to the person's other machines
//! and are listed as sites on an entry, and a lease is for this machine and for a time.

use rusqlite::{params, OptionalExtension};

use super::error::StoreError;
use super::store::Store;

pub(super) const SCHEMA: &str = "
    -- A lease: one agent (by its permanent uid) may sign in with one entry, on the listed sites, until `expires_at`, at most
    -- `cap_per_day` times a day. `entry_created_at` ties it to one incarnation of a reused entry id. `use_day` is the day
    -- number (milliseconds since the epoch divided by a day) `use_count` was counted for. `ended_at` is 0 while it holds.
    CREATE TABLE IF NOT EXISTS db_vault_leases (
        id               TEXT PRIMARY KEY,
        entry_id         TEXT NOT NULL,
        entry_created_at INTEGER NOT NULL,
        agent_uid        TEXT NOT NULL,
        agent            TEXT NOT NULL DEFAULT '',
        sites            TEXT NOT NULL DEFAULT '[]',
        tier             TEXT NOT NULL,
        reason           TEXT NOT NULL DEFAULT '',
        granted_at       INTEGER NOT NULL,
        expires_at       INTEGER NOT NULL,
        cap_per_day      INTEGER NOT NULL,
        use_day          INTEGER NOT NULL DEFAULT 0,
        use_count        INTEGER NOT NULL DEFAULT 0,
        ended_at         INTEGER NOT NULL DEFAULT 0,
        ended_by         TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_vault_leases_entry ON db_vault_leases (entry_id, agent_uid);
    -- One lease that has not ended for an agent and an entry: two asks at once cannot make two allowances.
    CREATE UNIQUE INDEX IF NOT EXISTS idx_vault_leases_live ON db_vault_leases (entry_id, agent_uid) WHERE ended_at = 0;
";

/// How long an ended or expired lease stays in the table (its history lines stay in the entry's history).
const KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// One lease, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseRow {
    pub id: String,
    pub entry_id: String,
    pub entry_created_at: i64,
    pub agent_uid: String,
    pub agent: String,
    /// Exact origins, a JSON array.
    pub sites: String,
    /// `test` or `leased`.
    pub tier: String,
    pub reason: String,
    pub granted_at: i64,
    pub expires_at: i64,
    pub cap_per_day: i64,
    pub use_day: i64,
    pub use_count: i64,
    pub ended_at: i64,
    pub ended_by: String,
}

const COLUMNS: &str = "id, entry_id, entry_created_at, agent_uid, agent, sites, tier, reason, granted_at, expires_at, cap_per_day, use_day, use_count, ended_at, ended_by";

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<LeaseRow> {
    Ok(LeaseRow {
        id: r.get(0)?,
        entry_id: r.get(1)?,
        entry_created_at: r.get(2)?,
        agent_uid: r.get(3)?,
        agent: r.get(4)?,
        sites: r.get(5)?,
        tier: r.get(6)?,
        reason: r.get(7)?,
        granted_at: r.get(8)?,
        expires_at: r.get(9)?,
        cap_per_day: r.get(10)?,
        use_day: r.get(11)?,
        use_count: r.get(12)?,
        ended_at: r.get(13)?,
        ended_by: r.get(14)?,
    })
}

/// A lease still holds: not ended, not past its time, and its entry is the one it was made for.
const LIVE: &str = "ended_at = 0 AND expires_at > ?1 AND EXISTS (SELECT 1 FROM db_vault_entries e WHERE e.id = entry_id AND e.created_at = entry_created_at AND e.id NOT IN (SELECT entry_id FROM db_vault_archived))";

impl Store {
    /// Keeps `lease`, only for the entry it was made for. False when that entry is gone or was made again. A lease of the same
    /// agent and entry that ran out is ended first (the agent holds one that has not ended, at most), and leases that ended
    /// or ran out over 30 days ago are dropped. Fails when the agent already holds a live lease on the entry: ask for it.
    pub fn vault_lease_add(&self, lease: &LeaseRow) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        tx.execute("DELETE FROM db_vault_leases WHERE (CASE WHEN ended_at > 0 THEN ended_at ELSE expires_at END) < ?1", params![lease.granted_at - KEEP_MS])?;
        tx.execute(
            "UPDATE db_vault_leases SET ended_at = ?3, ended_by = 'expired' WHERE entry_id = ?1 AND agent_uid = ?2 AND ended_at = 0 AND expires_at <= ?3",
            params![lease.entry_id, lease.agent_uid, lease.granted_at],
        )?;
        let n = tx.execute(
            "INSERT INTO db_vault_leases (id, entry_id, entry_created_at, agent_uid, agent, sites, tier, reason, granted_at, expires_at, cap_per_day)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11 WHERE EXISTS (SELECT 1 FROM db_vault_entries WHERE id = ?2 AND created_at = ?3)",
            params![lease.id, lease.entry_id, lease.entry_created_at, lease.agent_uid, lease.agent, lease.sites, lease.tier, lease.reason, lease.granted_at, lease.expires_at, lease.cap_per_day],
        )?;
        tx.commit()?;
        Ok(n > 0)
    }

    /// Sets the sites of lease `id` (a JSON array) to `sites` while it has not ended and still has the sites `was`: its expiry, cap and count stay as they are.
    pub fn vault_lease_set_sites(&self, id: &str, was: &str, sites: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_vault_leases SET sites = ?3 WHERE id = ?1 AND ended_at = 0 AND sites = ?2", params![id, was, sites])? > 0)
    }

    /// Gives back one sign-in counted for `day` on lease `id`: it was counted and then nothing was typed.
    pub fn vault_lease_release_use(&self, id: &str, day: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_vault_leases SET use_count = use_count - 1 WHERE id = ?1 AND use_day = ?2 AND use_count > 0", params![id, day])? > 0)
    }

    /// One lease, held or not.
    pub fn vault_lease_get(&self, id: &str) -> Result<Option<LeaseRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM db_vault_leases WHERE id = ?1"), params![id], row_of).optional()?)
    }

    /// The leases that hold at `now`, oldest first.
    pub fn vault_leases_live(&self, now: i64) -> Result<Vec<LeaseRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM db_vault_leases WHERE {LIVE} ORDER BY granted_at, id"))?;
        let rows = stmt.query_map(params![now], row_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The leases agent `uid` holds on `entry_id` at `now`.
    pub fn vault_leases_of(&self, entry_id: &str, agent_uid: &str, now: i64) -> Result<Vec<LeaseRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM db_vault_leases WHERE entry_id = ?2 AND agent_uid = ?3 AND {LIVE} ORDER BY granted_at, id"))?;
        let rows = stmt.query_map(params![now, entry_id, agent_uid], row_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Counts one sign-in against lease `id` for `day`, when it holds at `now` and today's count is under its cap: one
    /// statement, so two sign-ins at once cannot both take the last place. False when the lease does not hold or the cap
    /// is reached.
    pub fn vault_lease_use(&self, id: &str, day: i64, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            &format!(
                "UPDATE db_vault_leases SET use_day = ?2, use_count = CASE WHEN use_day = ?2 THEN use_count + 1 ELSE 1 END
                 WHERE id = ?3 AND {LIVE} AND (CASE WHEN use_day = ?2 THEN use_count ELSE 0 END) < cap_per_day"
            ),
            params![now, day, id],
        )?;
        Ok(n > 0)
    }

    /// Ends lease `id` now. False when it had ended already or does not exist.
    pub fn vault_lease_end(&self, id: &str, at: i64, by: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_vault_leases SET ended_at = ?2, ended_by = ?3 WHERE id = ?1 AND ended_at = 0", params![id, at, by])? > 0)
    }

    /// Ends every lease agent `uid` holds (the agent is gone); how many.
    pub fn vault_leases_end_agent(&self, agent_uid: &str, at: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_vault_leases SET ended_at = ?2, ended_by = 'agent removed' WHERE agent_uid = ?1 AND ended_at = 0", params![agent_uid, at])?)
    }
}
