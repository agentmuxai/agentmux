// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pairing ids this computer's own "Pair a browser" made (AgentMux Away). A browser is let in only on a pairing id that
//! is in here. See `db_away_offers` in migrations.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

/// What `away_reveal` decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reveal {
    /// The nonce may be shown to this pair: the first time, or the same pair again.
    Shown(Vec<u8>),
    /// Already shown to another pair: nothing more is shown for this offer.
    Refused,
    /// Not an offer made here that is still live, or its nonce is gone.
    NoOffer,
}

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

    /// Start an offer the person just asked for: its pairing id and the nonce it is committed to, in one step. Returns the earlier
    /// pairings it ended, or `None` when the id is not a new one (nothing is written then).
    pub fn away_offer_start(&self, pairing_id: &str, nonce: &[u8], now_ms: i64) -> Result<Option<Vec<String>>, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let known: i64 = tx.query_row("SELECT COUNT(*) FROM db_away_offers WHERE pairing_id = ?1", params![pairing_id], |row| row.get(0))?;
        if known > 0 {
            return Ok(None);
        }
        let earlier: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT pairing_id FROM db_away_offers WHERE pairing_id NOT IN (SELECT pairing_id FROM db_away_ended)
                 AND pairing_id NOT IN (SELECT pairing_id FROM db_away_compared)",
            )?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            let ids = rows.collect::<Result<Vec<String>, rusqlite::Error>>()?;
            ids
        };
        for id in &earlier {
            tx.execute("INSERT OR IGNORE INTO db_away_ended (pairing_id, ended_ms) VALUES (?1, ?2)", params![id, now_ms])?;
            tx.execute("DELETE FROM db_away_commit WHERE pairing_id = ?1", params![id])?;
        }
        tx.execute("INSERT INTO db_away_offers (pairing_id, created_ms) VALUES (?1, ?2)", params![pairing_id, now_ms])?;
        tx.execute(
            "INSERT OR REPLACE INTO db_away_commit (pairing_id, nonce, created_ms) VALUES (?1, ?2, ?3)",
            params![pairing_id, nonce, now_ms],
        )?;
        tx.commit()?;
        Ok(Some(earlier))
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

    /// Whether this computer ever made an offer.
    pub fn away_offer_any(&self) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_away_offers", [], |row| row.get(0))?;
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

    /// This computer ended this pairing because another key turned up for it: kept so the person is told. Only for an offer made here.
    pub fn away_stopped_put(&self, pairing_id: &str, stopped_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO db_away_stopped (pairing_id, stopped_ms) SELECT pairing_id, ?2 FROM db_away_offers WHERE pairing_id = ?1",
            params![pairing_id, stopped_ms],
        )?;
        Ok(())
    }

    /// Whether this pairing was ended for safety and the person has not dismissed it.
    pub fn away_stopped(&self, pairing_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_away_stopped WHERE pairing_id = ?1", params![pairing_id], |row| row.get(0))?;
        Ok(n > 0)
    }

    /// The pairings ended for safety that the person has not dismissed, each with the time its offer was made.
    pub fn away_stopped_list(&self) -> Result<Vec<(String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT s.pairing_id, o.created_ms FROM db_away_stopped s JOIN db_away_offers o ON o.pairing_id = s.pairing_id")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let out = rows.collect::<Result<Vec<(String, i64)>, rusqlite::Error>>()?;
        Ok(out)
    }

    /// The person dismissed it. The pairing stays ended.
    pub fn away_stopped_clear(&self, pairing_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM db_away_stopped WHERE pairing_id = ?1", params![pairing_id])?;
        Ok(())
    }

    /// The person compared the check codes and says they match: this pairing is for the browser key `jkt`. Only for an offer this
    /// computer made and the person has not disconnected, and only once: a pairing already confirmed for another key stays as it was.
    /// Returns whether the pairing is confirmed for this key.
    pub fn away_confirm(&self, pairing_id: &str, jkt: &str, confirmed_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        // One statement, so an offer that a newer one ends at this moment is not confirmed after it.
        conn.execute(
            "INSERT OR IGNORE INTO db_away_compared (pairing_id, jkt, confirmed_ms) SELECT pairing_id, ?2, ?3 FROM db_away_offers
             WHERE pairing_id = ?1 AND pairing_id NOT IN (SELECT pairing_id FROM db_away_ended)",
            params![pairing_id, jkt, confirmed_ms],
        )?;
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_away_compared WHERE pairing_id = ?1 AND jkt = ?2 AND pairing_id NOT IN (SELECT pairing_id FROM db_away_ended)",
            params![pairing_id, jkt],
            |row| row.get(0),
        )?;
        Ok(n > 0)
    }

    /// The browser key this pairing was confirmed for, if the person confirmed one.
    pub fn away_confirmed_jkt(&self, pairing_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT jkt FROM db_away_compared WHERE pairing_id = ?1")?;
        let mut rows = stmt.query(params![pairing_id])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    /// Keep the nonce an offer was committed to. Never replaced: an offer has one nonce for its whole life.
    pub fn away_commit_put(&self, pairing_id: &str, nonce: &[u8], created_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO db_away_commit (pairing_id, nonce, created_ms) SELECT pairing_id, ?2, ?3 FROM db_away_offers WHERE pairing_id = ?1",
            params![pairing_id, nonce, created_ms],
        )?;
        Ok(())
    }

    /// The nonce an offer was committed to, while it is kept. `None` for an offer that has none or whose nonce was deleted.
    pub fn away_commit_nonce(&self, pairing_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT nonce FROM db_away_commit WHERE pairing_id = ?1")?;
        let mut rows = stmt.query(params![pairing_id])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    /// The browser key and nonce the nonce of this offer was shown to, once it was.
    pub fn away_revealed_to(&self, pairing_id: &str) -> Result<Option<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT revealed_jkt, revealed_bnonce FROM db_away_commit WHERE pairing_id = ?1 AND revealed_jkt IS NOT NULL")?;
        let mut rows = stmt.query(params![pairing_id])?;
        Ok(match rows.next()? {
            Some(row) => Some((row.get(0)?, row.get(1)?)),
            None => None,
        })
    }

    /// Show this offer's nonce to one browser key and nonce, once. The first pair asked for is the pair it is shown to; the same pair
    /// again (a retry) gets the same answer; any other pair is refused for good, so a party that has seen the nonce cannot pick a
    /// second pair of its own after it. Only for an offer that is live here.
    pub fn away_reveal(&self, pairing_id: &str, jkt: &str, browser_nonce: &str, now_ms: i64) -> Result<Reveal, StoreError> {
        if !self.away_offer_live(pairing_id)? {
            return Ok(Reveal::NoOffer);
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let row: Option<(Vec<u8>, Option<String>, Option<String>)> = {
            let mut stmt = tx.prepare("SELECT nonce, revealed_jkt, revealed_bnonce FROM db_away_commit WHERE pairing_id = ?1")?;
            let mut rows = stmt.query(params![pairing_id])?;
            match rows.next()? {
                Some(r) => Some((r.get(0)?, r.get(1)?, r.get(2)?)),
                None => None,
            }
        };
        let out = match row {
            None => Reveal::NoOffer,
            Some((nonce, None, _)) => {
                tx.execute(
                    "UPDATE db_away_commit SET revealed_jkt = ?2, revealed_bnonce = ?3, revealed_ms = ?4 WHERE pairing_id = ?1 AND revealed_jkt IS NULL",
                    params![pairing_id, jkt, browser_nonce, now_ms],
                )?;
                Reveal::Shown(nonce)
            }
            Some((nonce, Some(j), Some(b))) if j == jkt && b == browser_nonce => Reveal::Shown(nonce),
            Some(_) => Reveal::Refused,
        };
        tx.commit()?;
        Ok(out)
    }

    /// Delete this offer's nonce: it is confirmed, disconnected or no longer wanted.
    pub fn away_commit_drop(&self, pairing_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM db_away_commit WHERE pairing_id = ?1", params![pairing_id])?;
        Ok(())
    }

    /// Delete the nonces of offers made before `before_ms` and never shown to anyone: the code expired unclaimed. Returns how many.
    pub fn away_commit_sweep(&self, before_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM db_away_commit WHERE revealed_jkt IS NULL AND created_ms < ?1", params![before_ms])?)
    }

    /// Whether a browser may be let in on this pairing: this computer made the offer and the person has not disconnected it.
    pub fn away_offer_live(&self, pairing_id: &str) -> Result<bool, StoreError> {
        Ok(self.away_offer_known(pairing_id)? && !self.away_offer_ended(pairing_id)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A nonce as the offer makes one: from the random source.
    fn fresh() -> [u8; 32] {
        crate::backend::viewer::away_proof::new_nonce().unwrap()
    }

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
    fn a_nonce_is_shown_to_one_pair_once_and_a_retry_gets_the_same_answer_and_no_other_pair_gets_it() {
        let store = Store::open_in_memory().unwrap();
        let id = "n".repeat(32);
        let nonce = fresh().to_vec();
        // Nothing is kept for an offer that was not made here.
        store.away_commit_put(&id, &nonce, 1).unwrap();
        assert_eq!(store.away_commit_nonce(&id).unwrap(), None);
        assert_eq!(store.away_reveal(&id, "jkt-a", "nonce-a", 2).unwrap(), Reveal::NoOffer);
        store.away_offer_insert(&id, 1).unwrap();
        store.away_commit_put(&id, &nonce, 1).unwrap();
        // A second put does not replace it.
        store.away_commit_put(&id, &fresh(), 5).unwrap();
        assert_eq!(store.away_commit_nonce(&id).unwrap(), Some(nonce.clone()));
        assert_eq!(store.away_revealed_to(&id).unwrap(), None);
        assert_eq!(store.away_reveal(&id, "jkt-a", "nonce-a", 2).unwrap(), Reveal::Shown(nonce.clone()));
        assert_eq!(store.away_revealed_to(&id).unwrap(), Some(("jkt-a".to_string(), "nonce-a".to_string())));
        // The same pair again: the same answer. Any other pair, in either part: refused, and what was shown stays.
        assert_eq!(store.away_reveal(&id, "jkt-a", "nonce-a", 3).unwrap(), Reveal::Shown(nonce.clone()));
        assert_eq!(store.away_reveal(&id, "jkt-b", "nonce-a", 4).unwrap(), Reveal::Refused);
        assert_eq!(store.away_reveal(&id, "jkt-a", "nonce-b", 4).unwrap(), Reveal::Refused);
        assert_eq!(store.away_revealed_to(&id).unwrap(), Some(("jkt-a".to_string(), "nonce-a".to_string())));
    }

    #[test]
    fn a_nonce_is_deleted_when_dropped_when_the_offer_is_disconnected_it_is_not_shown_and_when_swept_unclaimed() {
        let store = Store::open_in_memory().unwrap();
        let (dropped, ended, old, shown) = ("d".repeat(32), "e".repeat(32), "o".repeat(32), "s".repeat(32));
        for id in [&dropped, &ended, &old, &shown] {
            store.away_offer_insert(id, 1).unwrap();
            store.away_commit_put(id, &fresh(), 100).unwrap();
        }
        store.away_commit_drop(&dropped).unwrap();
        assert_eq!(store.away_commit_nonce(&dropped).unwrap(), None);
        assert_eq!(store.away_reveal(&dropped, "j", "n", 2).unwrap(), Reveal::NoOffer);
        // Disconnected: nothing more is shown, whatever is kept.
        store.away_offer_end(&ended, 2).unwrap();
        assert_eq!(store.away_reveal(&ended, "j", "n", 3).unwrap(), Reveal::NoOffer);
        // An unclaimed offer's nonce goes when the offer is old; one already shown is not the sweep's.
        assert!(matches!(store.away_reveal(&shown, "j", "n", 4).unwrap(), Reveal::Shown(_)));
        assert_eq!(store.away_commit_sweep(50).unwrap(), 0, "nothing is that old yet");
        assert_eq!(store.away_commit_sweep(1_000).unwrap(), 2, "the two that were never shown (the dropped one is already gone)");
        assert_eq!(store.away_commit_nonce(&shown).unwrap().is_some(), true);
        assert_eq!(store.away_commit_nonce(&old).unwrap(), None);
    }

    #[test]
    fn a_pairing_stopped_for_safety_is_remembered_until_dismissed_and_stays_ended() {
        let store = Store::open_in_memory().unwrap();
        let id = "s".repeat(32);
        // Not an offer made here: nothing is written.
        store.away_stopped_put(&id, 1).unwrap();
        assert!(!store.away_stopped(&id).unwrap());
        store.away_offer_insert(&id, 1).unwrap();
        store.away_offer_end(&id, 2).unwrap();
        store.away_stopped_put(&id, 2).unwrap();
        store.away_stopped_put(&id, 3).unwrap();
        assert!(store.away_stopped(&id).unwrap());
        store.away_stopped_clear(&id).unwrap();
        assert!(!store.away_stopped(&id).unwrap());
        assert!(!store.away_offer_live(&id).unwrap());
    }

    #[test]
    fn a_new_offer_ends_the_earlier_unconfirmed_ones_and_keeps_the_confirmed_ones() {
        let store = Store::open_in_memory().unwrap();
        let (confirmed, waiting, shown, new) = ("c".repeat(32), "w".repeat(32), "s".repeat(32), "n".repeat(32));
        for id in [&confirmed, &waiting, &shown] {
            store.away_offer_insert(id, 1).unwrap();
            store.away_commit_put(id, &fresh(), 1).unwrap();
        }
        assert!(store.away_confirm(&confirmed, "key-a", 2).unwrap());
        assert!(matches!(store.away_reveal(&shown, "j", "n", 2).unwrap(), Reveal::Shown(_)));
        let nonce = fresh().to_vec();
        let mut ended = store.away_offer_start(&new, &nonce, 3).unwrap().unwrap();
        ended.sort();
        assert_eq!(ended, vec![shown.clone(), waiting.clone()]);
        for id in [&waiting, &shown] {
            assert!(store.away_offer_ended(id).unwrap());
            assert_eq!(store.away_commit_nonce(id).unwrap(), None);
            assert!(!store.away_confirm(id, "j", 4).unwrap(), "an ended one is not confirmed");
        }
        assert!(store.away_offer_live(&confirmed).unwrap());
        assert!(store.away_offer_live(&new).unwrap());
        assert_eq!(store.away_commit_nonce(&new).unwrap(), Some(nonce));
    }

    #[test]
    fn an_offer_with_a_pairing_id_already_used_here_is_refused_and_changes_nothing() {
        let store = Store::open_in_memory().unwrap();
        let (used, waiting) = ("u".repeat(32), "w".repeat(32));
        let nonce = fresh().to_vec();
        assert!(store.away_offer_start(&used, &nonce, 1).unwrap().is_some());
        store.away_offer_insert(&waiting, 2).unwrap();
        assert_eq!(store.away_offer_start(&used, &fresh(), 3).unwrap(), None);
        assert_eq!(store.away_commit_nonce(&used).unwrap(), Some(nonce));
        assert!(store.away_offer_live(&waiting).unwrap(), "nothing is ended for a refused one");
        // Also one that was ended.
        store.away_offer_end(&used, 4).unwrap();
        assert_eq!(store.away_offer_start(&used, &fresh(), 5).unwrap(), None);
        assert!(!store.away_offer_live(&used).unwrap());
    }

    #[test]
    fn a_confirmation_of_an_earlier_version_is_not_kept_and_one_made_now_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("away.db");
        let (before, now) = ("b".repeat(32), "n".repeat(32));
        Store::open(&path).unwrap().away_offer_insert(&before, 1).unwrap();
        {
            // As an earlier version wrote it.
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE IF NOT EXISTS db_away_confirmed (pairing_id TEXT PRIMARY KEY, jkt TEXT NOT NULL, confirmed_ms INTEGER NOT NULL);")
                .unwrap();
            conn.execute("INSERT INTO db_away_confirmed (pairing_id, jkt, confirmed_ms) VALUES (?1, 'key-a', 2)", params![before]).unwrap();
        }
        {
            let store = Store::open(&path).unwrap();
            assert_eq!(store.away_confirmed_jkt(&before).unwrap(), None);
            assert!(store.away_offer_live(&before).unwrap(), "still known, so it can be disconnected");
            store.away_offer_insert(&now, 3).unwrap();
            assert!(store.away_confirm(&now, "key-b", 4).unwrap());
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.away_confirmed_jkt(&now).unwrap().as_deref(), Some("key-b"));
        assert_eq!(store.away_confirmed_jkt(&before).unwrap(), None);
    }

    #[test]
    fn the_stopped_pairings_are_listed_until_dismissed() {
        let store = Store::open_in_memory().unwrap();
        let id = "s".repeat(32);
        store.away_offer_insert(&id, 7).unwrap();
        assert!(store.away_stopped_list().unwrap().is_empty());
        store.away_offer_end(&id, 8).unwrap();
        store.away_stopped_put(&id, 8).unwrap();
        assert_eq!(store.away_stopped_list().unwrap(), vec![(id.clone(), 7)]);
        store.away_stopped_clear(&id).unwrap();
        assert!(store.away_stopped_list().unwrap().is_empty());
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
