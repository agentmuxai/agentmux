// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pairing ids this computer's own "Pair a browser" made (AgentMux Away). A browser is let in only on a pairing id that
//! is in here. See `db_away_offers` in migrations.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

impl Store {
    /// Remember a pairing id this computer's person just offered. Offering again is not an error.
    pub fn away_offer_insert(&self, pairing_id: &str, created_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO db_away_offers (pairing_id, created_ms) VALUES (?1, ?2)",
            params![pairing_id, created_ms],
        )?;
        Ok(())
    }

    /// Whether this computer made an offer with this pairing id.
    pub fn away_offer_known(&self, pairing_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_away_offers WHERE pairing_id = ?1",
            params![pairing_id],
            |row| row.get(0),
        )?;
        Ok(n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offer_is_known_only_after_this_computer_made_it() {
        let store = Store::open_in_memory().unwrap();
        let mine = "a".repeat(32);
        assert!(!store.away_offer_known(&mine).unwrap());
        store.away_offer_insert(&mine, 1_000).unwrap();
        assert!(store.away_offer_known(&mine).unwrap());
        assert!(!store.away_offer_known(&"b".repeat(32)).unwrap());
    }

    #[test]
    fn offering_the_same_id_again_is_not_an_error() {
        let store = Store::open_in_memory().unwrap();
        let id = "c".repeat(32);
        store.away_offer_insert(&id, 1).unwrap();
        store.away_offer_insert(&id, 2).unwrap();
        assert!(store.away_offer_known(&id).unwrap());
    }
}
