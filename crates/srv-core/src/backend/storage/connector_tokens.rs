// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A connector's OAuth secrets, sealed at rest with the Vault key
//! (`SPEC_CONNECTOR_TOKENS_SEALED_AT_REST_2026_12_14.md`, #50052 item 3).
//!
//! One row per account and one per provider, in `shared/identity-store.db`, the store that holds the
//! Vault: an account's token blob (the full `TokenBlob` JSON, the short-lived access token included)
//! and a provider's saved BYO client, sealed with the Vault key. The associated data binds a row to
//! what it belongs to (`connector-token-v1:<account_id>`, `connector-client-v1:<provider>`), so a row
//! copied elsewhere does not open.
//!
//! The table is in no sync collection: these secrets never leave the machine. A row that does not
//! open is fail-closed, like a sealed signing key: the account reads as needing to be connected
//! again, with what the person can do, and nothing is re-minted over it.
//!
//! This module is storage only. `identity::oauth_tokens` owns the migration from `secret_store`
//! (which is where an older account's blob lives) and the read/write seams the OAuth code uses.

use rusqlite::{params, Connection};

use super::error::StoreError;
use super::seal_probe::{column_exists, table_exists, SealedProbe};
use super::signing_key_seal;
use super::store::Store;

use crate::backend::vault::seal;

/// Opens every sealed connector token and saved client with `key`.
pub(crate) fn probe_sealed(conn: &Connection, key: &seal::Key) -> Result<SealedProbe, StoreError> {
    let mut probe = SealedProbe::default();
    if !table_exists(conn, "db_connector_tokens")? || !column_exists(conn, "db_connector_tokens", "sealed")? {
        return Ok(probe);
    }
    let mut stmt = conn.prepare("SELECT account_id, sealed FROM db_connector_tokens")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
    for row in rows {
        let (account_id, sealed) = row?;
        if sealed.is_empty() {
            continue;
        }
        probe.note_checked(1);
        let aad = match account_id.strip_prefix("client:") {
            Some(provider) => client_aad(provider),
            None => token_aad(&account_id),
        };
        if seal::open(key, &aad, &sealed).is_err() {
            probe.note_failure("a connector secret sealed with the Vault key");
        }
    }
    Ok(probe)
}

/// Additive, no schema-version bump: an older build keeps opening the identity store and simply
/// never reads this table. The secrets must never be synced, so the table is in no collection.
pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_connector_tokens (
    account_id TEXT PRIMARY KEY,
    sealed     BLOB NOT NULL,
    updated_at INTEGER NOT NULL
);";

/// What the person can do when a sealed connector secret cannot be opened. Same shape as the signing
/// keys' line, and for the same reason: there is no consent prompt, only the missing key.
pub(super) const RESTORE: &str = "restore the Vault key from the keychain (on a headless host, from the backup of \
     the same build), then connect the account again if it still asks; no new token is made over a sealed one";

/// The row of an account's token blob, and what it is bound to.
pub(super) fn token_aad(account_id: &str) -> String {
    format!("connector-token-v1:{account_id}")
}

/// The row of a provider's saved BYO client, and what it is bound to.
pub(super) fn client_row(provider: &str) -> String {
    format!("client:{provider}")
}

pub(super) fn client_aad(provider: &str) -> String {
    format!("connector-client-v1:{provider}")
}

/// A store without the connector schema (the per-channel fallback, or an older file) has no
/// `db_connector_tokens` table. That is "no sealed row", not an error: the OS store stays in use.
fn missing_table_sqlite(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(_, Some(msg)) if msg.contains("no such table"))
}

fn is_missing_table(e: &StoreError) -> bool {
    matches!(e, StoreError::Sqlite(sql) if missing_table_sqlite(sql)) || e.to_string().contains("no such table")
}

fn open_row(row_id: &str, aad: &str, sealed: &[u8]) -> Result<String, StoreError> {
    // A sealed row exists: no new Vault key may be made from here on, whatever this process could
    // count at startup.
    seal::note_sealed_data();
    if let Some(reason) = signing_key_seal::unavailable() {
        return Err(StoreError::Other(reason));
    }
    let key = match seal::cached() {
        Some(key) => key,
        // A locked keyring is said as it is: restoring a key would not help.
        None => seal::key(false).map_err(|e| {
            StoreError::Other(if crate::identity::linux_keyring::is_locked() { e } else { format!("{e}; connector secrets: {RESTORE}") })
        })?,
    };
    let parts = seal::open(&key, aad, sealed).map_err(|e| {
        StoreError::Other(format!("the sealed connector secret for {row_id} can't be opened: {e}; {RESTORE}"))
    })?;
    parts
        .get("value")
        .map(str::to_string)
        .ok_or_else(|| StoreError::Other(format!("the sealed connector secret for {row_id} holds no value; {RESTORE}")))
}

impl Store {
    fn sealed_row_load(&self, row_id: &str, aad: &str) -> Result<Option<String>, StoreError> {
        let sealed = {
            let conn = self.conn.lock().unwrap();
            let result = (|| -> Result<Option<Vec<u8>>, StoreError> {
                let mut stmt = conn.prepare("SELECT sealed FROM db_connector_tokens WHERE account_id = ?1")?;
                match stmt.query_row(params![row_id], |r| r.get::<_, Vec<u8>>(0)) {
                    Ok(sealed) => Ok(Some(sealed)),
                    Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                    Err(e) => Err(e.into()),
                }
            })();
            match result {
                Ok(Some(sealed)) => sealed,
                Ok(None) => return Ok(None),
                Err(e) if is_missing_table(&e) => return Ok(None),
                Err(e) => return Err(e),
            }
        };
        let value = open_row(row_id, aad, &sealed)?;
        crate::backend::transcript::withhold::register(&value);
        Ok(Some(value))
    }

    /// Seal `value` for `aad`, opened back under the same key. `None` when no Vault key is readable
    /// or the value did not seal and open back to itself.
    fn sealed_for(aad: &str, value: &str, row_id: &str) -> Option<Vec<u8>> {
        let key = seal::cached()?;
        match signing_key_seal::seal_value(&key, aad, value) {
            Ok(sealed) if signing_key_seal::opens_with_key(&key, aad, &sealed, value) => Some(sealed),
            Ok(_) => {
                tracing::warn!(row_id, "connector secrets: a sealed value did not open back; it stays in the secret store");
                None
            }
            Err(e) => {
                tracing::warn!(row_id, error = %e, "connector secrets: a value could not be sealed; it stays in the secret store");
                None
            }
        }
    }

    /// Seal `value` under `row_id`. `true` when it is sealed at rest; `false` when no Vault key is
    /// readable (or the sealed value did not open back), in which case the caller keeps the value in
    /// `secret_store` and a later read or the boot pass seals it.
    fn sealed_row_save(&self, row_id: &str, aad: &str, value: &str) -> Result<bool, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let Some(sealed) = Self::sealed_for(aad, value, row_id) else { return Ok(false) };
        let conn = self.conn.lock().unwrap();
        let written = conn.execute(
            "INSERT INTO db_connector_tokens (account_id, sealed, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(account_id) DO UPDATE SET sealed = excluded.sealed, updated_at = excluded.updated_at",
            params![row_id, sealed, agentmux_common::time::now_secs()],
        );
        match written {
            Ok(_) => Ok(true),
            Err(e) if missing_table_sqlite(&e) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Seal `value` under `row_id` only when no row exists there yet (the first-read migration and
    /// the boot pass): a delayed migration must never overwrite a newer pair another reader wrote.
    /// `true` when this call wrote the row; `false` when a row already exists or nothing could be
    /// sealed.
    fn sealed_row_insert(&self, row_id: &str, aad: &str, value: &str) -> Result<bool, StoreError> {
        let _writing = crate::backend::vault::write_lock();
        let Some(sealed) = Self::sealed_for(aad, value, row_id) else { return Ok(false) };
        let conn = self.conn.lock().unwrap();
        let written = conn.execute(
            "INSERT OR IGNORE INTO db_connector_tokens (account_id, sealed, updated_at) VALUES (?1, ?2, ?3)",
            params![row_id, sealed, agentmux_common::time::now_secs()],
        );
        match written {
            Ok(changed) => Ok(changed > 0),
            Err(e) if missing_table_sqlite(&e) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn sealed_row_delete(&self, row_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        match conn.execute("DELETE FROM db_connector_tokens WHERE account_id = ?1", params![row_id]) {
            Ok(_) => Ok(()),
            Err(e) if missing_table_sqlite(&e) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    fn sealed_row_exists(&self, row_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let counted: Result<i64, rusqlite::Error> = conn.query_row(
            "SELECT COUNT(*) FROM db_connector_tokens WHERE account_id = ?1",
            params![row_id],
            |r| r.get(0),
        );
        match counted {
            Ok(n) => Ok(n > 0),
            Err(e) if missing_table_sqlite(&e) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Whether a sealed row exists for `account_id` (it may not open in this process). A save that
    /// could not seal must not put a newer OS copy under a row a read prefers.
    pub fn connector_token_exists(&self, account_id: &str) -> Result<bool, StoreError> {
        self.sealed_row_exists(account_id)
    }

    /// An account's sealed token blob, or `None` when it keeps none here. A sealed row that does not
    /// open is an error, never "no token": a caller must not treat it as a fresh account.
    pub fn connector_token_load(&self, account_id: &str) -> Result<Option<String>, StoreError> {
        self.sealed_row_load(account_id, &token_aad(account_id))
    }

    /// Seal `value` as `account_id`'s token blob.
    pub fn connector_token_save(&self, account_id: &str, value: &str) -> Result<bool, StoreError> {
        self.sealed_row_save(account_id, &token_aad(account_id), value)
    }

    /// Seal `value` as `account_id`'s token blob only if no row exists yet (the first-read migration):
    /// `true` when this call wrote the row; `false` when a row already exists or nothing could be
    /// sealed. Two readers that both saw no row must not let the slower one overwrite a newer pair.
    pub fn connector_token_insert(&self, account_id: &str, value: &str) -> Result<bool, StoreError> {
        self.sealed_row_insert(account_id, &token_aad(account_id), value)
    }

    pub fn connector_token_delete(&self, account_id: &str) -> Result<(), StoreError> {
        self.sealed_row_delete(account_id)
    }

    /// A provider's saved BYO client (the `SavedClient` JSON), sealed under `client:<provider>`, or
    /// `None` when there is none here.
    pub fn connector_client_load(&self, provider: &str) -> Result<Option<String>, StoreError> {
        self.sealed_row_load(&client_row(provider), &client_aad(provider))
    }

    /// Seal `value` as `provider`'s saved BYO client.
    pub fn connector_client_save(&self, provider: &str, value: &str) -> Result<bool, StoreError> {
        self.sealed_row_save(&client_row(provider), &client_aad(provider), value)
    }

    /// Seal `value` as `provider`'s saved BYO client only if no row exists yet (the boot migration).
    pub fn connector_client_insert(&self, provider: &str, value: &str) -> Result<bool, StoreError> {
        self.sealed_row_insert(&client_row(provider), &client_aad(provider), value)
    }

    pub fn connector_client_delete(&self, provider: &str) -> Result<(), StoreError> {
        self.sealed_row_delete(&client_row(provider))
    }

    /// How many connector secrets are sealed here (token rows and client rows): the sealed-data guard
    /// counts these, so no new Vault key is made over them.
    pub fn sealed_connector_secret_count(&self) -> i64 {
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

    fn sealed_bytes(store: &Store, row_id: &str) -> Vec<u8> {
        store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT sealed FROM db_connector_tokens WHERE account_id = ?1", params![row_id], |r| r.get(0))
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
        assert_eq!(store.sealed_connector_secret_count(), 1);
    }

    #[test]
    fn a_token_behind_a_locked_keyring_is_told_to_be_unlocked_not_restored() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        use crate::identity::linux_keyring::fake;
        seal::use_test_key();
        let store = store();
        store.connector_token_save("acct-1", r#"{"refresh_token":"r"}"#).unwrap();
        seal::forget_cached();
        fake::set_locked(true);
        let said = store.connector_token_load("acct-1").unwrap_err().to_string();
        assert!(said.contains("Unlock in the Vault") && !said.contains("restore the Vault key"), "{said}");
        fake::set_locked(false);
    }

    #[test]
    fn a_saved_client_is_a_row_of_its_own() {
        seal::use_test_key();
        let store = store();
        let client = r#"{"client_id":"id","client_secret":"secret"}"#;
        assert!(store.connector_client_save("google", client).unwrap());
        assert_eq!(store.connector_client_load("google").unwrap().as_deref(), Some(client));
        assert!(store.connector_token_load("google").unwrap().is_none(), "a client is not an account token");
        assert_eq!(store.sealed_connector_secret_count(), 1);
    }

    #[test]
    fn a_sealed_row_moved_elsewhere_does_not_open() {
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
        // A token row copied over a client row's id does not open either: the AAD names the kind.
        let token = sealed_bytes(&store, "owner");
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_connector_tokens (account_id, sealed, updated_at) VALUES ('client:slack', ?1, 1)",
                params![token],
            )
            .unwrap();
        assert!(store.connector_client_load("slack").is_err());
    }

    #[test]
    fn deleting_removes_the_row() {
        seal::use_test_key();
        let store = store();
        store.connector_token_save("acct-1", r#"{"refresh_token":"r"}"#).unwrap();
        store.connector_token_delete("acct-1").unwrap();
        assert!(store.connector_token_load("acct-1").unwrap().is_none());
        assert_eq!(store.sealed_connector_secret_count(), 0);
    }

    #[test]
    fn an_insert_if_absent_never_overwrites_a_newer_row() {
        seal::use_test_key();
        let store = store();
        assert!(store.connector_token_insert("acct-1", r#"{"access_token":"old"}"#).unwrap());
        assert!(
            !store.connector_token_insert("acct-1", r#"{"access_token":"newer"}"#).unwrap(),
            "an existing row is left alone"
        );
        assert_eq!(store.connector_token_load("acct-1").unwrap().as_deref(), Some(r#"{"access_token":"old"}"#));
    }
}
