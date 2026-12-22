// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Storage for the sealed harness sign-ins and the materialization journal
//! (SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13.md).
//!
//! A sealed sign-in is one provider/account/file-role ciphertext, sealed and
//! opened by `identity::signin_seal` with the Vault key. Nothing here is a
//! Vault entry, so it never syncs, shares, versions or appears in the pane.
//! The journal names the files that are unsealed on disk for a run.

use rusqlite::{params, Connection};

use super::error::StoreError;
use super::seal_probe::{column_exists, table_exists, SealedProbe};
use super::store::Store;

use crate::backend::vault::seal;

/// Opens every sealed provider sign-in with `key`.
pub(crate) fn probe_sealed(conn: &Connection, key: &seal::Key) -> Result<SealedProbe, StoreError> {
    let mut probe = SealedProbe::default();
    if !table_exists(conn, "db_sealed_signins")? || !column_exists(conn, "db_sealed_signins", "sealed")? {
        return Ok(probe);
    }
    let mut stmt = conn.prepare("SELECT provider, account_id, role, sealed FROM db_sealed_signins")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Vec<u8>>(3)?))
    })?;
    for row in rows {
        let (provider, account_id, role, sealed) = row?;
        if sealed.is_empty() {
            continue;
        }
        probe.note_checked(1);
        let aad = crate::identity::signin_seal::aad_of(&provider, &account_id, &role);
        if seal::open(key, &aad, &sealed).is_err() {
            probe.note_failure("a sealed provider sign-in");
        }
    }
    Ok(probe)
}

/// A file role of a sealed sign-in: the role name and its path under the account home.
pub const CODEX_AUTH: &str = "codex-auth";

impl Store {
    /// The ciphertext of `provider`/`account_id`/`role`, if one is sealed.
    pub fn sealed_signin_get(&self, provider: &str, account_id: &str, role: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT sealed FROM db_sealed_signins WHERE provider = ?1 AND account_id = ?2 AND role = ?3")?;
        match stmt.query_row(params![provider, account_id, role], |row| row.get::<_, Vec<u8>>(0)) {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Whether any role of `provider`/`account_id` is sealed.
    pub fn sealed_signin_any(&self, provider: &str, account_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_sealed_signins WHERE provider = ?1 AND account_id = ?2",
            params![provider, account_id],
            |row| row.get(0),
        )?;
        Ok(n > 0)
    }

    /// Replaces the sealed value of one role.
    pub fn sealed_signin_put(&self, provider: &str, account_id: &str, role: &str, sealed: &[u8]) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_sealed_signins (provider, account_id, role, sealed, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (provider, account_id, role) DO UPDATE SET sealed = excluded.sealed, updated_at = excluded.updated_at",
            params![provider, account_id, role, sealed, agentmux_common::time::now_ms()],
        )?;
        Ok(())
    }

    /// Forgets the sealed value of one role.
    pub fn sealed_signin_delete(&self, provider: &str, account_id: &str, role: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM db_sealed_signins WHERE provider = ?1 AND account_id = ?2 AND role = ?3",
            params![provider, account_id, role],
        )?;
        Ok(())
    }

    /// Every sealed role of a provider: `(account_id, role)`.
    pub fn sealed_signin_roles(&self, provider: &str) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT account_id, role FROM db_sealed_signins WHERE provider = ?1")?;
        let rows = stmt.query_map(params![provider], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Records that one role's file is on disk for a run.
    pub fn signin_materialized_put(&self, provider: &str, account_id: &str, role: &str, dir: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_signin_materialized (provider, account_id, role, dir, materialized_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (provider, account_id, role) DO UPDATE SET dir = excluded.dir, materialized_at = excluded.materialized_at",
            params![provider, account_id, role, dir, agentmux_common::time::now_ms()],
        )?;
        Ok(())
    }

    /// Forgets the journal entry of one role (its file is sealed and gone).
    pub fn signin_materialized_delete(&self, provider: &str, account_id: &str, role: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM db_signin_materialized WHERE provider = ?1 AND account_id = ?2 AND role = ?3",
            params![provider, account_id, role],
        )?;
        Ok(())
    }

    /// Every materialized role: `(provider, account_id, role, dir, materialized_at)`.
    pub fn signin_materialized_list(&self) -> Result<Vec<(String, String, String, String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT provider, account_id, role, dir, materialized_at FROM db_signin_materialized")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}
