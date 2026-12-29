// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A database standing in for one that did not open, or that this srv left to another version's. Accounts and credentials saved there are never
//! copied back, so the next start, which opens the real database, would not have them: saving one is
//! refused instead.

use super::error::StoreError;
use super::store::Store;

/// What the person is told when a save is refused.
pub const STAND_IN_REFUSAL: &str =
    "Nothing was saved: AgentMux could not open your accounts database. Restart AgentMux and try again.";

/// The same when this srv has given the shared folder up to an AgentMux of another version.
pub const GIVEN_UP_REFUSAL: &str =
    "Nothing was saved: an AgentMux of another version is using your accounts. Close it, restart this one and try again.";

/// The tables that hold accounts and credentials, in a database that has them.
const ACCOUNT_TABLES: [&str; 4] = [
    "db_accounts",
    "db_agent_identity_links",
    "db_agent_credentials",
    "db_muxbus_credentials",
];

impl Store {
    /// From now until this srv stops, this connection adds and changes no account or credential; each try fails with
    /// `refusal`, which goes into the database's own words as it is (no apostrophe).
    /// Reading and removing still work: an agent that is deleted takes its rows with it.
    pub fn refuse_account_saves(&self, refusal: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        for table in ACCOUNT_TABLES {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type = 'table' AND name = ?1)",
                [table],
                |row| row.get(0),
            )?;
            if !exists {
                continue;
            }
            for change in ["INSERT", "UPDATE"] {
                conn.execute_batch(&format!(
                    "CREATE TEMP TRIGGER IF NOT EXISTS stand_in_{change}_{table} BEFORE {change} ON main.{table} \
                     BEGIN SELECT RAISE(ABORT, '{refusal}'); END;"
                ))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stand_in_saves_no_account_or_credential() {
        let store = Store::open_in_memory().unwrap();
        store
            .agent_credential_save("kept", "client", "secret", "https://example.com/token")
            .unwrap();

        store.refuse_account_saves(STAND_IN_REFUSAL).unwrap();
        store.refuse_account_saves(STAND_IN_REFUSAL).unwrap(); // asked twice is fine

        let new =
            store.agent_credential_save("new", "client", "secret", "https://example.com/token");
        assert!(new.unwrap_err().to_string().contains(STAND_IN_REFUSAL));
        let changed =
            store.agent_credential_save("kept", "other", "secret", "https://example.com/token");
        assert!(changed.unwrap_err().to_string().contains(STAND_IN_REFUSAL));

        // What was there is still read, and can still be removed.
        assert_eq!(
            store
                .agent_credential_load("kept")
                .unwrap()
                .unwrap()
                .client_id,
            "client"
        );
        store.agent_credential_delete("kept").unwrap();
        assert!(store.agent_credential_load("kept").unwrap().is_none());
    }

    #[test]
    fn the_person_is_told_which_database_and_why() {
        let told = crate::registry::shared_guard::unavailable_incident(
            "identity-store.db",
            "file is not a database",
            "1.2.3",
        );
        assert_eq!(told.kind, "shared_store_unavailable");
        assert!(
            told.what.contains("identity-store.db") && told.what.contains("1.2.3"),
            "{}",
            told.what
        );
        assert_eq!(told.cause.as_deref(), Some("file is not a database"));
        assert!(told.did.iter().any(|d| d.contains("not saved")));
    }
}
