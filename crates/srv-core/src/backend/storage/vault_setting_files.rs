// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which settings files have had a grant of their own for a setting that reads a Vault key (`vault::setting_key`),
//! kept apart from the grant itself so that it outlives the grant being taken back. A row is a grant's name and
//! nothing else.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_vault_setting_files (
        grant_name TEXT PRIMARY KEY
    );
";

impl Store {
    /// Notes that the file `grant_name` names has had a grant of its own.
    pub fn vault_setting_file_note(&self, grant_name: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("INSERT OR IGNORE INTO db_vault_setting_files (grant_name) VALUES (?1)", params![grant_name])?;
        Ok(())
    }

    /// Whether that was ever noted.
    pub fn vault_setting_file_noted(&self, grant_name: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_vault_setting_files WHERE grant_name = ?1", params![grant_name], |r| r.get(0))?;
        Ok(n > 0)
    }
}
