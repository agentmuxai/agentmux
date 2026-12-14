// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A connector account's OAuth tokens, sealed at rest with the Vault key
//! (`SPEC_CONNECTOR_TOKENS_SEALED_AT_REST_2026_12_14.md`, #50052 item 3).
//!
//! One row per account in `shared/identity-store.db`, the store that holds the Vault: the refresh
//! token and the per-account client secret, as JSON, sealed with the Vault key. The access token is
//! not stored at all (srv keeps the live one in memory). The associated data binds a row to its
//! account (`connector-token-v1:<account_id>`), so a row copied to another account does not open.
//!
//! The table is in no sync collection: these tokens never leave the machine. A row that does not
//! open is fail-closed, like a sealed signing key: the account reads as needing to be connected
//! again, with what the person can do, and nothing is re-minted over it.
//!
//! This module is storage only. `identity::oauth_tokens` owns the migration from `secret_store`
//! (which is where an older account's blob lives), the in-memory access token and the read/write
//! seams the OAuth code already uses.

use rusqlite::params;

use super::error::StoreError;
use super::signing_key_seal;
use super::store::Store;

use crate::backend::vault::seal;

/// Additive, no schema-version bump: an older build keeps opening the identity store and simply
/// never reads this table. The tokens must never be synced, so the table is in no collection.
pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_connector_tokens (
    account_id TEXT PRIMARY KEY,
    sealed     BLOB NOT NULL,
    updated_at INTEGER NOT NULL
);";

/// What the person can do when a sealed connector token cannot be opened. Same shape as the signing
/// keys' line, and for the same reason: there is no consent prompt, only the missing key.
pub(super) const RESTORE: &str = "restore the Vault key from the keychain (on a headless host, from the backup of \
     the same build), then connect the account again if it still asks; no new token is made over a sealed one";

/// What a sealed row is bound to: the account, and the format.
fn aad(account_id: &str) -> String {
    format!("connector-token-v1:{account_id}")
}

fn open_grant(account_id: &str, sealed: &[u8]) -> Result<String, StoreError> {
    // A sealed row exists: no new Vault key may be made from here on, whatever this process could
    // count at startup.
    seal::note_sealed_data();
    if let Some(reason) = signing_key_seal::unavailable() {
        return Err(StoreError::Other(reason));
    }
    let key = match seal::cached() {
        Some(key) => key,
        None => seal::key(false)
            .map_err(|e| StoreError::Other(format!("{e}; connector tokens: {RESTORE}")))?,
    };
    let parts = seal::open(&key, &aad(account_id), sealed)
        .map_err(|e| StoreError::Other(format!("the connector token for this account can't be opened: {e}; {RESTORE}")))?;
    parts
        .get("value")
        .map(str::to_string)
        .ok_or_else(|| StoreError::Other(format!("the sealed connector token holds no value; {RESTORE}")))
}

impl Store {
    /// An account's sealed connector token (the JSON `{refresh_token, client_secret, expires_at}`),
    /// or `None` when it keeps none here. A sealed row that does not open is an error, never "no
    /// token": a caller must not treat it as a fresh account.
    pub fn connector_token_load(&self, account_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT sealed FROM db_connector_tokens WHERE account_id = ?1")?;
        match stmt.query_row(params![account_id], |r| r.get::<_, Vec<u8>>(0)) {
            Ok(sealed) => {
                let value = open_grant(account_id, &sealed)?;
                crate::backend::transcript::withhold::register(&value);
                Ok(Some(value))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Seal `value` as `account_id`'s connector token. `true` when it is sealed at rest; `false`
    /// when no Vault key is readable (or the sealed value did not open back), in which case the
    /// caller keeps the value in `secret_store` and a later read or the boot pass seals it.
    pub fn connector_token_save(&self, account_id: &str, value: &str) -> Result<bool, StoreError> {
        let aad = aad(account_id);
        let Some(key) = seal::cached() else { return Ok(false) };
        let sealed = match signing_key_seal::seal_value(&key, &aad, value) {
            Ok(sealed) if signing_key_seal::opens_with_key(&key, &aad, &sealed, value) => sealed,
            Ok(_) => {
                tracing::warn!(account_id, "connector tokens: a sealed token did not open back; it stays in the secret store");
                return Ok(false);
            }
            Err(e) => {
                tracing::warn!(account_id, error = %e, "connector tokens: a token could not be sealed; it stays in the secret store");
                return Ok(false);
            }
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_connector_tokens (account_id, sealed, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(account_id) DO UPDATE SET sealed = excluded.sealed, updated_at = excluded.updated_at",
            params![account_id, sealed, agentmux_common::time::now_secs()],
        )?;
        Ok(true)
    }

    /// Remove an account's sealed connector token (the account is being deleted).
    pub fn connector_token_delete(&self, account_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM db_connector_tokens WHERE account_id = ?1", params![account_id])?;
        Ok(())
    }

    /// How many accounts keep a sealed connector token: the sealed-data guard counts these, so no
    /// new Vault key is made over them.
    pub fn sealed_connector_token_count(&self) -> i64 {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT COUNT(*) FROM db_connector_tokens", [], |r| r.get(0)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::vault::seal;

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store.conn.lock().unwrap().execute_batch(SCHEMA).unwrap();
        store
    }

    fn sealed_bytes(store: &Store, account_id: &str) -> Vec<u8> {
        store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT sealed FROM db_connector_tokens WHERE account_id = ?1", params![account_id], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn a_saved_token_reads_back_and_holds_no_plaintext() {
        seal::use_test_key();
        let store = store();
        let blob = r#"{"access_token":"an-access-token","refresh_token":"a-refresh-token"}"#;
        assert!(store.connector_token_save("acct-1", blob).unwrap(), "a readable key seals it");
        assert!(
            !sealed_bytes(&store, "acct-1").windows(7).any(|w| w == b"refresh"),
            "the sealed bytes hold no plaintext"
        );
        assert_eq!(store.connector_token_load("acct-1").unwrap().as_deref(), Some(blob));
        assert_eq!(store.sealed_connector_token_count(), 1);
    }

    #[test]
    fn a_sealed_row_moved_to_another_account_does_not_open() {
        seal::use_test_key();
        let store = store();
        store.connector_token_save("owner", r#"{"refresh_token":"r"}"#).unwrap();
        // Read the bytes before taking the connection: both lock the same mutex.
        let sealed = sealed_bytes(&store, "owner");
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_connector_tokens (account_id, sealed, updated_at) VALUES ('thief', ?1, 1)",
                params![sealed],
            )
            .unwrap();
        let err = store.connector_token_load("thief").unwrap_err().to_string();
        assert!(err.contains("can't be opened") || err.contains("not open"), "{err}");
    }

    #[test]
    fn deleting_removes_the_row() {
        seal::use_test_key();
        let store = store();
        store.connector_token_save("acct-1", r#"{"refresh_token":"r"}"#).unwrap();
        store.connector_token_delete("acct-1").unwrap();
        assert!(store.connector_token_load("acct-1").unwrap().is_none());
        assert_eq!(store.sealed_connector_token_count(), 0);
    }
}
