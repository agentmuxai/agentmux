// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The installations of the AgentMux GitHub App the person unlinked on this computer (Connectors →
//! Accounts), so that "Check for installations" leaves them unlinked (`identity::github_installs`).
//! AgentMux Cloud keeps no link once it is ended, so this is the only record that the person ended it.
//!
//! Kept per AgentMux Cloud account, in the identity store, which every channel on this computer
//! shares. The table is in no sync collection.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

/// Additive, no schema-version bump: an older build keeps opening the identity store and never reads
/// this table.
pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_github_unlinked (
    cloud_sub       TEXT NOT NULL,
    installation_id INTEGER NOT NULL,
    account_login   TEXT NOT NULL,
    unlinked_at     INTEGER NOT NULL,
    PRIMARY KEY (cloud_sub, installation_id)
);";

impl Store {
    /// `(installation id, GitHub login)` of what `cloud_sub` unlinked, the oldest first.
    pub fn github_unlinked(&self, cloud_sub: &str) -> Result<Vec<(u64, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT installation_id, account_login FROM db_github_unlinked
             WHERE cloud_sub = ?1 ORDER BY unlinked_at, installation_id",
        )?;
        let rows = stmt.query_map(params![cloud_sub], |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?)))?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Remember that the person ended this link.
    pub fn github_unlinked_add(&self, cloud_sub: &str, installation_id: u64, account_login: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_github_unlinked (cloud_sub, installation_id, account_login, unlinked_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(cloud_sub, installation_id) DO UPDATE SET account_login = excluded.account_login",
            params![cloud_sub, installation_id as i64, account_login, agentmux_common::time::now_ms()],
        )?;
        Ok(())
    }

    /// Forget it: the installation is linked again.
    pub fn github_unlinked_forget(&self, cloud_sub: &str, installation_id: u64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM db_github_unlinked WHERE cloud_sub = ?1 AND installation_id = ?2",
            params![cloud_sub, installation_id as i64],
        )?;
        Ok(())
    }
}
