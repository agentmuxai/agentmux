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

    /// The person disconnected this pairing: it is never let in again, across restarts. Kept (not deleted), so the cloud can be
    /// told again after a failure. Returns whether this computer made the offer.
    pub fn away_offer_end(&self, pairing_id: &str, ended_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO db_away_ended (pairing_id, ended_ms) SELECT pairing_id, ?2 FROM db_away_offers WHERE pairing_id = ?1",
            params![pairing_id, ended_ms],
        )?;
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_away_ended WHERE pairing_id = ?1", params![pairing_id], |row| row.get(0))?;
        Ok(n > 0)
    }

    /// Whether the person disconnected this pairing from this computer.
    pub fn away_offer_ended(&self, pairing_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_away_ended WHERE pairing_id = ?1", params![pairing_id], |row| row.get(0))?;
        Ok(n > 0)
    }

    /// The person compared the check codes and says they match: this pairing is for the browser key `jkt`. Only for an offer this
    /// computer made and the person has not disconnected, and only once: a pairing already confirmed for another key stays as it was.
    /// Returns whether the pairing is confirmed for this key.
    pub fn away_confirm(&self, pairing_id: &str, jkt: &str, confirmed_ms: i64) -> Result<bool, StoreError> {
        if !self.away_offer_live(pairing_id)? {
            return Ok(false);
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO db_away_confirmed (pairing_id, jkt, confirmed_ms) VALUES (?1, ?2, ?3)",
            params![pairing_id, jkt, confirmed_ms],
        )?;
        let stored: String = conn.query_row("SELECT jkt FROM db_away_confirmed WHERE pairing_id = ?1", params![pairing_id], |row| row.get(0))?;
        Ok(stored == jkt)
    }

    /// The browser key this pairing was confirmed for, if the person confirmed one.
    pub fn away_confirmed_jkt(&self, pairing_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT jkt FROM db_away_confirmed WHERE pairing_id = ?1")?;
        let mut rows = stmt.query(params![pairing_id])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    /// Whether a browser may be let in on this pairing: this computer made the offer and the person has not disconnected it.
    pub fn away_offer_live(&self, pairing_id: &str) -> Result<bool, StoreError> {
        Ok(self.away_offer_known(pairing_id)? && !self.away_offer_ended(pairing_id)?)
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
    fn a_pairing_is_confirmed_once_for_one_key_and_only_while_it_is_live() {
        let store = Store::open_in_memory().unwrap();
        let id = "d".repeat(32);
        // Not an offer made here: nothing is written.
        assert!(!store.away_confirm(&id, "key-a", 1).unwrap());
        assert_eq!(store.away_confirmed_jkt(&id).unwrap(), None);
        store.away_offer_insert(&id, 1).unwrap();
        assert_eq!(store.away_confirmed_jkt(&id).unwrap(), None);
        assert!(store.away_confirm(&id, "key-a", 2).unwrap());
        assert_eq!(store.away_confirmed_jkt(&id).unwrap().as_deref(), Some("key-a"));
        // Again for the same key is fine; for another key it is refused and the first stays.
        assert!(store.away_confirm(&id, "key-a", 3).unwrap());
        assert!(!store.away_confirm(&id, "key-b", 4).unwrap());
        assert_eq!(store.away_confirmed_jkt(&id).unwrap().as_deref(), Some("key-a"));
        // A disconnected pairing is not confirmed again.
        let ended = "e".repeat(32);
        store.away_offer_insert(&ended, 1).unwrap();
        store.away_offer_end(&ended, 2).unwrap();
        assert!(!store.away_confirm(&ended, "key-a", 3).unwrap());
        assert_eq!(store.away_confirmed_jkt(&ended).unwrap(), None);
    }

    #[test]
    fn offering_the_same_id_again_is_not_an_error() {
        let store = Store::open_in_memory().unwrap();
        let id = "c".repeat(32);
        store.away_offer_insert(&id, 1).unwrap();
        store.away_offer_insert(&id, 2).unwrap();
        assert!(store.away_offer_known(&id).unwrap());
    }

    #[test]
    fn a_disconnected_pairing_is_not_live_but_is_still_known_so_the_cloud_can_be_told_again() {
        let store = Store::open_in_memory().unwrap();
        let id = "d".repeat(32);
        assert!(!store.away_offer_end(&id, 5).unwrap(), "not this computer's offer: nothing recorded");
        assert!(!store.away_offer_ended(&id).unwrap());
        store.away_offer_insert(&id, 1).unwrap();
        assert!(store.away_offer_live(&id).unwrap());
        assert!(store.away_offer_end(&id, 5).unwrap());
        assert!(store.away_offer_known(&id).unwrap());
        assert!(store.away_offer_ended(&id).unwrap());
        assert!(!store.away_offer_live(&id).unwrap());
        assert!(store.away_offer_end(&id, 9).unwrap(), "ending again is not an error");
    }

    #[test]
    fn a_disconnect_survives_opening_the_store_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("away.db");
        let id = "e".repeat(32);
        {
            let store = Store::open(&path).unwrap();
            store.away_offer_insert(&id, 1).unwrap();
            assert!(store.away_offer_live(&id).unwrap());
            store.away_offer_end(&id, 2).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert!(!store.away_offer_live(&id).unwrap());
        assert!(store.away_offer_known(&id).unwrap());
    }
}
