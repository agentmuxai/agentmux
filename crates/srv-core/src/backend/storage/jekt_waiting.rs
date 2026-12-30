// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The messages that wait on the person (`TIER=sensitive`, `ESCALATE=required`) and what became of each: srv's own record, which the
//! lead's `verify`, `confirm`, `dismiss` and `raise` read and change, and which the timer reads to pass an unanswered message to the
//! person. Nothing here is read from a message's words except the sender it names and the trust label AgentMux gave it.
//!
//! Rows live in `db_jekt_waiting`, created on first use without a schema bump (like `db_jekt_seen`): additive, and reversible by
//! dropping the table. A row that is decided is kept for a week, as the history of what a lead decided, and removed after.

use rusqlite::{params, Row};

use super::error::StoreError;
use super::store::Store;
use crate::backend::reactive::types::FailedChecks;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_jekt_waiting (
        target     TEXT NOT NULL,
        msg_id     TEXT NOT NULL,
        sender     TEXT NOT NULL,
        trust      TEXT NOT NULL,
        lead       TEXT NOT NULL,
        state      TEXT NOT NULL,
        arrived_at INTEGER NOT NULL,
        decided_by TEXT NOT NULL DEFAULT '',
        decided_at INTEGER NOT NULL DEFAULT 0,
        block_id   TEXT NOT NULL DEFAULT '',
        action     TEXT NOT NULL DEFAULT '',
        asks_credential INTEGER NOT NULL DEFAULT 0,
        origin     TEXT NOT NULL DEFAULT '',
        digest     TEXT NOT NULL DEFAULT '',
        seen_at    INTEGER NOT NULL DEFAULT 0,
        first_state TEXT NOT NULL DEFAULT '',
        told_at_ms INTEGER NOT NULL DEFAULT 0,
        failed_checks TEXT NOT NULL DEFAULT '',
        PRIMARY KEY (target, msg_id)
    );";

/// The table, created if there is none, and brought up to date if an older build made it: a column added later is added here (the
/// table ships on installs from before `origin`, `digest`, `seen_at`, `first_state`, `told_at_ms` and `failed_checks`). A row from before
/// `failed_checks`, or one an older build makes, has none: which checks failed is then not known.
fn ready(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    let has = |column: &str| -> Result<bool, StoreError> {
        Ok(conn.query_row("SELECT COUNT(*) FROM pragma_table_info('db_jekt_waiting') WHERE name = ?1", params![column], |r| r.get::<_, i64>(0))? > 0)
    };
    for column in ["origin", "digest", "failed_checks"] {
        if !has(column)? {
            conn.execute_batch(&format!("ALTER TABLE db_jekt_waiting ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"))?;
        }
    }
    for column in ["seen_at", "told_at_ms"] {
        if !has(column)? {
            conn.execute_batch(&format!("ALTER TABLE db_jekt_waiting ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0"))?;
        }
    }
    if !has("first_state")? {
        conn.execute_batch("ALTER TABLE db_jekt_waiting ADD COLUMN first_state TEXT NOT NULL DEFAULT ''")?;
    }
    Ok(())
}

/// How long a decided row is kept.
const KEEP_DECIDED_SECS: i64 = 7 * 24 * 3600;

/// Where a waiting message stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitState {
    /// Waits for the lead.
    Waiting,
    /// The lead confirmed it.
    Confirmed,
    /// The lead dismissed it.
    Dismissed,
    /// The lead, or the timer, passed it to the person.
    Raised,
}

impl WaitState {
    pub fn as_str(self) -> &'static str {
        match self {
            WaitState::Waiting => "waiting",
            WaitState::Confirmed => "confirmed",
            WaitState::Dismissed => "dismissed",
            WaitState::Raised => "raised",
        }
    }

    fn parse(word: &str) -> WaitState {
        match word {
            "confirmed" => WaitState::Confirmed,
            "dismissed" => WaitState::Dismissed,
            "raised" => WaitState::Raised,
            _ => WaitState::Waiting,
        }
    }
}

/// One waiting message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingRow {
    /// The agent it waits on, in lower case.
    pub target: String,
    pub msg_id: String,
    /// The sender the marker names, in lower case.
    pub sender: String,
    /// The `TRUST=` label it was delivered with.
    pub trust: String,
    /// The agent that decides, in lower case, when it arrived.
    pub lead: String,
    pub state: WaitState,
    pub arrived_at: i64,
    /// Who decided it (the lead's name, or `timer`), empty while it waits.
    pub decided_by: String,
    pub decided_at: i64,
    /// The pane the message was delivered to (what its turn-gate mark is kept under).
    pub block_id: String,
    /// The sensitive action the message declared (`release`, `deploy`, `spend`, `delete_secret`), or empty.
    pub action: String,
    /// The words asked for a credential (the scan of the delivered text, made once, at delivery).
    pub asks_credential: bool,
    /// The install the copy came from when it came over the LAN with an install envelope that held (srv's own record of the route, never
    /// from the message), or empty.
    pub origin: String,
    /// The digest of the words delivered (`jekt_drone_sent::words_digest`), made once, at delivery: what a record of what a drone run
    /// sent is compared with.
    pub digest: String,
    /// When its lead was told of it (unix ms); 0 while nobody was.
    pub told_at_ms: i64,
    /// The checks of it that failed when it was delivered; `None` when the row does not say (made before they were kept, or unreadable).
    pub failed: Option<FailedChecks>,
}

impl WaitingRow {
    /// The agent that was asked to decide it when it arrived. Its agent's seat may name another lead by now.
    pub fn asked(&self) -> &str {
        &self.lead
    }
}

/// A message that has just been delivered and waits on the person.
#[derive(Debug, Clone, Copy)]
pub struct NewWaiting<'a> {
    pub target: &'a str,
    pub msg_id: &'a str,
    pub sender: &'a str,
    pub trust: &'a str,
    pub lead: &'a str,
    pub block_id: &'a str,
    pub action: &'a str,
    pub asks_credential: bool,
    pub origin: &'a str,
    pub digest: &'a str,
    pub failed: FailedChecks,
}

fn read(r: &Row<'_>) -> rusqlite::Result<WaitingRow> {
    Ok(WaitingRow {
        target: r.get(0)?,
        msg_id: r.get(1)?,
        sender: r.get(2)?,
        trust: r.get(3)?,
        lead: r.get(4)?,
        state: WaitState::parse(&r.get::<_, String>(5)?),
        arrived_at: r.get(6)?,
        decided_by: r.get(7)?,
        decided_at: r.get(8)?,
        block_id: r.get(9)?,
        action: r.get(10)?,
        asks_credential: r.get::<_, i64>(11)? != 0,
        origin: r.get(12)?,
        digest: r.get(13)?,
        told_at_ms: r.get(14)?,
        failed: r.get::<_, String>(15).ok().as_deref().and_then(FailedChecks::from_stored),
    })
}

const COLUMNS: &str = "target, msg_id, sender, trust, lead, state, arrived_at, decided_by, decided_at, block_id, action, asks_credential, origin, digest, told_at_ms, failed_checks";

impl Store {
    /// Record that `msg_id` waits on `target` for `lead`. A message already recorded keeps its row and state: a second delivery of
    /// the same message never reopens one that was decided. Rows decided more than a week before `now` are removed. Whether a row was
    /// recorded (false: there already was one).
    pub fn jekt_waiting_add(&self, new: &NewWaiting<'_>, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO db_jekt_waiting (target, msg_id, sender, trust, lead, state, arrived_at, block_id, action, asks_credential, origin, digest, failed_checks)
             VALUES (?1, ?2, ?3, ?4, ?5, 'waiting', ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                new.target.to_lowercase(),
                new.msg_id,
                new.sender.to_lowercase(),
                new.trust,
                new.lead.to_lowercase(),
                now,
                new.block_id,
                new.action,
                i64::from(new.asks_credential),
                new.origin,
                new.digest,
                new.failed.stored()
            ],
        )? == 1;
        conn.execute("DELETE FROM db_jekt_waiting WHERE state != 'waiting' AND decided_at <= ?1", params![now - KEEP_DECIDED_SECS])?;
        Ok(inserted)
    }

    /// A second delivery of the message `msg_id` came with failed checks its row does not have: `failed` is all of them now.
    pub fn jekt_waiting_failed(&self, target: &str, msg_id: &str, failed: FailedChecks) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        conn.execute("UPDATE db_jekt_waiting SET failed_checks = ?3 WHERE target = ?1 AND msg_id = ?2", params![target.to_lowercase(), msg_id, failed.stored()])?;
        Ok(())
    }

    /// The lead of the message `msg_id` was told of it, and not before `told_at_ms` (unix ms).
    pub fn jekt_waiting_told(&self, target: &str, msg_id: &str, told_at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        conn.execute("UPDATE db_jekt_waiting SET told_at_ms = ?3 WHERE target = ?1 AND msg_id = ?2", params![target.to_lowercase(), msg_id, told_at_ms])?;
        Ok(())
    }

    /// The row for a message waiting on `target`, whatever its state.
    pub fn jekt_waiting_get(&self, target: &str, msg_id: &str) -> Result<Option<WaitingRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let sql = format!("SELECT {COLUMNS} FROM db_jekt_waiting WHERE target = ?1 AND msg_id = ?2");
        Ok(conn.query_row(&sql, params![target.to_lowercase(), msg_id], read).ok())
    }

    /// The messages of the pane `block_id` that were passed to the person at or after `since` and that they have not yet put away, newest
    /// first. At most 50.
    pub fn jekt_waiting_raised_in_block(&self, block_id: &str, since: i64) -> Result<Vec<WaitingRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let sql = format!("SELECT {COLUMNS} FROM db_jekt_waiting WHERE block_id = ?1 AND state = 'raised' AND seen_at = 0 AND decided_at >= ?2 ORDER BY decided_at DESC, msg_id LIMIT 50");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![block_id, since], read)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The panes that have a message waiting for a lead, or one passed to the person at or after `since`.
    pub fn jekt_waiting_open_blocks(&self, since: i64) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let mut stmt = conn.prepare("SELECT DISTINCT block_id FROM db_jekt_waiting WHERE block_id != '' AND (state = 'waiting' OR (state = 'raised' AND seen_at = 0 AND decided_at >= ?1))")?;
        let blocks = stmt.query_map(params![since], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(blocks)
    }

    /// The person put away the card of these messages of the pane `block_id` (Dismiss): they are no longer named as passed to them, so a
    /// window that opens later, or reloads, does not draw the card again. Only a row that was raised, and only in that pane. How many rows.
    pub fn jekt_waiting_seen(&self, block_id: &str, msg_ids: &[String], now: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let mut changed = 0;
        for msg_id in msg_ids {
            changed += conn.execute(
                "UPDATE db_jekt_waiting SET seen_at = ?3 WHERE block_id = ?1 AND msg_id = ?2 AND state = 'raised' AND seen_at = 0",
                params![block_id, msg_id, now],
            )?;
        }
        Ok(changed)
    }

    /// Two different messages came under one id for `target`: the row is passed to the person, whatever it was. `true` when it was not
    /// theirs already and not put away, and already marked as a collision. The row keeps where the first message stood (`waiting`,
    /// `confirmed`, `dismissed` or `raised`), for the card the person is shown. The id is the sender's to choose, so a second message under it must never ride on the first one's answer,
    /// nor on the person's having put the first one away: the card comes back.
    pub fn jekt_waiting_collided(&self, target: &str, msg_id: &str, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let changed = conn.execute(
            "UPDATE db_jekt_waiting SET first_state = CASE WHEN decided_by = 'collision' THEN first_state ELSE state END, state = 'raised', decided_by = 'collision',
                 decided_at = ?3, seen_at = 0 WHERE target = ?1 AND msg_id = ?2 AND (state != 'raised' OR seen_at != 0 OR decided_by != 'collision')",
            params![target.to_lowercase(), msg_id, now],
        )?;
        Ok(changed == 1)
    }

    /// The messages of the pane `block_id` that were passed to the person because two different ones came under their id, at or after
    /// `since` and not put away: the id, where the first message stood when the second came, and when. Newest first, at most 50.
    pub fn jekt_waiting_collisions_in_block(&self, block_id: &str, since: i64) -> Result<Vec<(String, String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let mut stmt = conn.prepare(
            "SELECT msg_id, first_state, decided_at FROM db_jekt_waiting
             WHERE block_id = ?1 AND state = 'raised' AND decided_by = 'collision' AND seen_at = 0 AND decided_at >= ?2 ORDER BY decided_at DESC, msg_id LIMIT 50",
        )?;
        let rows = stmt.query_map(params![block_id, since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The person lifted the mark of the pane `block_id` (typed in it, or cleared the mark): every message still waiting there is theirs
    /// now, decided as confirmed by `person`, so the timer and a lead's late answer leave it alone. How many rows.
    pub fn jekt_waiting_released_by_person(&self, block_id: &str, now: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        Ok(conn.execute(
            "UPDATE db_jekt_waiting SET state = 'confirmed', decided_by = 'person', decided_at = ?2 WHERE block_id = ?1 AND state = 'waiting'",
            params![block_id, now],
        )?)
    }

    /// The messages recorded for the pane `block_id` that its lead has in hand or has answered (not those raised to the person), newest first:
    /// the person's card is not drawn for them. At most 200.
    pub fn jekt_waiting_in_block(&self, block_id: &str) -> Result<Vec<WaitingRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let sql = format!("SELECT {COLUMNS} FROM db_jekt_waiting WHERE block_id = ?1 AND state != 'raised' ORDER BY arrived_at DESC, msg_id LIMIT 200");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![block_id], read)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every row for the message id `msg_id`, whoever it waits on and whatever its state.
    pub fn jekt_waiting_by_msg(&self, msg_id: &str) -> Result<Vec<WaitingRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let sql = format!("SELECT {COLUMNS} FROM db_jekt_waiting WHERE msg_id = ?1 ORDER BY arrived_at, target");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![msg_id], read)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The messages still waiting for `lead`, oldest first.
    pub fn jekt_waiting_for_lead(&self, lead: &str) -> Result<Vec<WaitingRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let sql = format!("SELECT {COLUMNS} FROM db_jekt_waiting WHERE lead = ?1 AND state = 'waiting' ORDER BY arrived_at, msg_id");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![lead.to_lowercase()], read)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The messages that have waited for their lead since `now - wait_secs` or longer, oldest first.
    pub fn jekt_waiting_overdue(&self, now: i64, wait_secs: i64) -> Result<Vec<WaitingRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let sql = format!("SELECT {COLUMNS} FROM db_jekt_waiting WHERE state = 'waiting' AND arrived_at <= ?1 ORDER BY arrived_at, msg_id");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![now - wait_secs], read)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Decide a message that is still waiting: it becomes `to` (never `Waiting`), by `by`, at `now`. `true` when this call decided it;
    /// `false` when the message is unknown or was decided already, so a message is decided once, by whoever gets there first.
    pub fn jekt_waiting_decide(&self, target: &str, msg_id: &str, to: WaitState, by: &str, now: i64) -> Result<bool, StoreError> {
        if to == WaitState::Waiting {
            return Ok(false);
        }
        let conn = self.conn.lock().unwrap();
        ready(&conn)?;
        let changed = conn.execute(
            "UPDATE db_jekt_waiting SET state = ?3, decided_by = ?4, decided_at = ?5 WHERE target = ?1 AND msg_id = ?2 AND state = 'waiting'",
            params![target.to_lowercase(), msg_id, to.as_str(), by.to_lowercase(), now],
        )?;
        Ok(changed == 1)
    }
}

#[cfg(test)]
impl Store {
    /// Every later insert into the waiting table fails, as a full or broken disk would make it.
    pub(crate) fn jekt_waiting_refuse_inserts(&self) {
        let conn = self.conn.lock().unwrap();
        ready(&conn).unwrap();
        conn.execute_batch("CREATE TRIGGER refuse_jekt_waiting BEFORE INSERT ON db_jekt_waiting BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;").unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn new<'a>(target: &'a str, msg: &'a str, sender: &'a str, lead: &'a str) -> NewWaiting<'a> {
        NewWaiting { target, msg_id: msg, sender, trust: "self-declared", lead, block_id: "block-1", action: "", asks_credential: false, origin: "", digest: "", failed: FailedChecks::default() }
    }

    fn add(s: &Store, msg: &str, now: i64) {
        s.jekt_waiting_add(&new("Beeb", msg, "Drone", "AgentY"), now).unwrap();
    }

    #[test]
    fn a_message_is_recorded_waiting_for_its_lead_with_names_in_lower_case() {
        let s = store();
        add(&s, "m-1", 1_000);
        let row = s.jekt_waiting_get("BEEB", "m-1").unwrap().unwrap();
        assert_eq!((row.target.as_str(), row.sender.as_str(), row.lead.as_str()), ("beeb", "drone", "agenty"));
        assert_eq!((row.trust.as_str(), row.state, row.arrived_at, row.decided_by.as_str()), ("self-declared", WaitState::Waiting, 1_000, ""));
        assert!(s.jekt_waiting_get("beeb", "m-2").unwrap().is_none());
        assert!(s.jekt_waiting_get("other", "m-1").unwrap().is_none(), "a row is for one agent and one message id");
    }

    #[test]
    fn the_pane_the_action_and_the_credential_scan_are_kept_with_the_row() {
        let s = store();
        let with = NewWaiting { block_id: "block-9", action: "deploy", asks_credential: true, ..new("beeb", "m-1", "drone", "agenty") };
        s.jekt_waiting_add(&with, 1_000).unwrap();
        let row = s.jekt_waiting_get("beeb", "m-1").unwrap().unwrap();
        assert_eq!((row.block_id.as_str(), row.action.as_str(), row.asks_credential), ("block-9", "deploy", true));
    }

    #[test]
    fn the_checks_that_failed_are_kept_with_the_row_and_a_row_that_does_not_say_is_not_known() {
        let s = store();
        let failed = FailedChecks { host: true, wan: true, ..Default::default() };
        s.jekt_waiting_add(&NewWaiting { failed, ..new("beeb", "m-1", "drone", "agenty") }, 1_000).unwrap();
        add(&s, "m-2", 1_000);
        let kept = |msg: &str| s.jekt_waiting_get("beeb", msg).unwrap().unwrap().failed;
        assert_eq!((kept("m-1"), kept("m-2")), (Some(failed), Some(FailedChecks::default())));
        for text in ["''", "'a-check-added-later'", "'none,host'", "x'00ff'"] {
            s.conn.lock().unwrap().execute_batch(&format!("UPDATE db_jekt_waiting SET failed_checks = {text};")).unwrap();
            assert_eq!((kept("m-1"), kept("m-2")), (None, None), "{text}");
        }
    }

    #[test]
    fn a_message_is_decided_once_by_whoever_gets_there_first() {
        let s = store();
        add(&s, "m-1", 1_000);
        assert!(s.jekt_waiting_decide("beeb", "m-1", WaitState::Confirmed, "AgentY", 1_100).unwrap());
        assert!(!s.jekt_waiting_decide("beeb", "m-1", WaitState::Dismissed, "timer", 1_200).unwrap(), "a decided message is not decided again");
        let row = s.jekt_waiting_get("beeb", "m-1").unwrap().unwrap();
        assert_eq!((row.state, row.decided_by.as_str(), row.decided_at), (WaitState::Confirmed, "agenty", 1_100));
        assert!(!s.jekt_waiting_decide("beeb", "nothing", WaitState::Raised, "agenty", 1_300).unwrap(), "an unknown message is not decided");
        add(&s, "m-2", 1_000);
        assert!(!s.jekt_waiting_decide("beeb", "m-2", WaitState::Waiting, "agenty", 1_300).unwrap(), "a message is not decided back to waiting");
    }

    #[test]
    fn the_person_releasing_a_pane_decides_what_waits_there_and_nothing_else() {
        let s = store();
        add(&s, "m-1", 1_000);
        s.jekt_waiting_add(&NewWaiting { block_id: "block-2", ..new("beeb", "m-2", "drone", "agenty") }, 1_000).unwrap();
        add(&s, "m-3", 1_000);
        s.jekt_waiting_decide("beeb", "m-3", WaitState::Dismissed, "agenty", 1_050).unwrap();
        assert_eq!(s.jekt_waiting_released_by_person("block-1", 1_100).unwrap(), 1);
        let row = s.jekt_waiting_get("beeb", "m-1").unwrap().unwrap();
        assert_eq!((row.state, row.decided_by.as_str(), row.decided_at), (WaitState::Confirmed, "person", 1_100));
        assert_eq!(s.jekt_waiting_get("beeb", "m-2").unwrap().unwrap().state, WaitState::Waiting, "another pane's message still waits");
        assert_eq!(s.jekt_waiting_get("beeb", "m-3").unwrap().unwrap().state, WaitState::Dismissed, "a decided message keeps its answer");
        assert_eq!(s.jekt_waiting_released_by_person("block-1", 1_200).unwrap(), 0);
    }

    #[test]
    fn a_table_an_older_build_made_gets_its_new_columns_and_keeps_its_rows() {
        let s = store();
        s.conn
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TABLE db_jekt_waiting (target TEXT NOT NULL, msg_id TEXT NOT NULL, sender TEXT NOT NULL, trust TEXT NOT NULL, lead TEXT NOT NULL,
                 state TEXT NOT NULL, arrived_at INTEGER NOT NULL, decided_by TEXT NOT NULL DEFAULT '', decided_at INTEGER NOT NULL DEFAULT 0,
                 block_id TEXT NOT NULL DEFAULT '', action TEXT NOT NULL DEFAULT '', asks_credential INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (target, msg_id));
                 INSERT INTO db_jekt_waiting (target, msg_id, sender, trust, lead, state, arrived_at) VALUES ('beeb', 'old', 'drone', 'self-declared', 'agenty', 'waiting', 5);",
            )
            .unwrap();
        let old = s.jekt_waiting_get("beeb", "old").unwrap().unwrap();
        assert_eq!((old.origin.as_str(), old.digest.as_str(), old.arrived_at), ("", "", 5), "the row from before the columns is still there");
        assert_eq!(old.failed, None, "it does not say which checks failed, which is not that none did");
        let with = NewWaiting { origin: "atrium~1", digest: "d", ..new("beeb", "m-1", "drone", "agenty") };
        assert!(s.jekt_waiting_add(&with, 1_000).unwrap());
        let row = s.jekt_waiting_get("beeb", "m-1").unwrap().unwrap();
        assert_eq!((row.origin.as_str(), row.digest.as_str()), ("atrium~1", "d"));
    }

    #[test]
    fn a_message_the_person_put_away_is_no_longer_named_as_passed_to_them() {
        let s = store();
        add(&s, "m-1", 10);
        add(&s, "m-2", 11);
        add(&s, "m-3", 12);
        assert!(s.jekt_waiting_decide("beeb", "m-1", WaitState::Raised, "timer", 20).unwrap());
        assert!(s.jekt_waiting_decide("beeb", "m-2", WaitState::Raised, "agenty", 21).unwrap());
        assert_eq!(s.jekt_waiting_raised_in_block("block-1", 0).unwrap().len(), 2);
        // m-3 still waits for its lead: putting it away changes nothing, nor does another pane's id.
        let ids = vec!["m-1".to_string(), "m-3".to_string()];
        assert_eq!(s.jekt_waiting_seen("block-1", &ids, 30).unwrap(), 1);
        assert_eq!(s.jekt_waiting_seen("block-2", &ids, 30).unwrap(), 0);
        assert_eq!(s.jekt_waiting_seen("block-1", &ids, 31).unwrap(), 0, "put away once");
        let left: Vec<_> = s.jekt_waiting_raised_in_block("block-1", 0).unwrap().into_iter().map(|r| r.msg_id).collect();
        assert_eq!(left, vec!["m-2".to_string()]);
        assert_eq!(s.jekt_waiting_get("beeb", "m-3").unwrap().unwrap().state, WaitState::Waiting);
        assert_eq!(s.jekt_waiting_open_blocks(0).unwrap(), vec!["block-1".to_string()], "m-2 and m-3 still keep the pane open");
    }

    #[test]
    fn a_second_message_under_an_id_the_person_put_away_brings_its_card_back() {
        let s = store();
        add(&s, "m-1", 10);
        assert!(s.jekt_waiting_decide("beeb", "m-1", WaitState::Raised, "timer", 20).unwrap());
        assert_eq!(s.jekt_waiting_seen("block-1", &["m-1".to_string()], 30).unwrap(), 1);
        assert!(s.jekt_waiting_raised_in_block("block-1", 0).unwrap().is_empty());
        assert!(s.jekt_waiting_collided("beeb", "m-1", 40).unwrap(), "put away is not the same as answered for the second message");
        let back = s.jekt_waiting_raised_in_block("block-1", 0).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!((back[0].decided_by.as_str(), back[0].decided_at), ("collision", 40));
        assert!(!s.jekt_waiting_collided("beeb", "m-1", 50).unwrap(), "already theirs and not put away: nothing changes");
    }

    #[test]
    fn a_collision_keeps_where_the_first_message_stood_and_is_named_until_it_is_put_away() {
        let s = store();
        for (msg, state) in [("m-w", None), ("m-c", Some(WaitState::Confirmed)), ("m-d", Some(WaitState::Dismissed)), ("m-r", Some(WaitState::Raised))] {
            add(&s, msg, 10);
            if let Some(state) = state {
                assert!(s.jekt_waiting_decide("beeb", msg, state, "agenty", 20).unwrap());
            }
            assert!(s.jekt_waiting_collided("beeb", msg, 40).unwrap(), "{msg}");
        }
        let mut named: Vec<_> = s.jekt_waiting_collisions_in_block("block-1", 0).unwrap().into_iter().map(|(m, first, at)| (m, first, at)).collect();
        named.sort();
        assert_eq!(
            named,
            vec![
                ("m-c".to_string(), "confirmed".to_string(), 40),
                ("m-d".to_string(), "dismissed".to_string(), 40),
                ("m-r".to_string(), "raised".to_string(), 40),
                ("m-w".to_string(), "waiting".to_string(), 40),
            ]
        );
        // A third message under the id changes nothing, and neither does the person's putting it away followed by a second collision:
        // the first message's state is kept, and the card comes back.
        assert!(!s.jekt_waiting_collided("beeb", "m-d", 50).unwrap());
        assert_eq!(s.jekt_waiting_seen("block-1", &["m-d".to_string()], 60).unwrap(), 1);
        assert!(s.jekt_waiting_collided("beeb", "m-d", 70).unwrap());
        let back: Vec<_> = s.jekt_waiting_collisions_in_block("block-1", 0).unwrap().into_iter().filter(|(m, _, _)| m == "m-d").collect();
        assert_eq!(back, vec![("m-d".to_string(), "dismissed".to_string(), 70)]);
        // Raised for another reason, then two messages: the row is marked as a collision too.
        add(&s, "m-t", 11);
        assert!(s.jekt_waiting_decide("beeb", "m-t", WaitState::Raised, "timer", 21).unwrap());
        assert!(s.jekt_waiting_collisions_in_block("block-1", 0).unwrap().iter().all(|(m, _, _)| m != "m-t"));
        assert!(s.jekt_waiting_collided("beeb", "m-t", 41).unwrap());
        assert!(s.jekt_waiting_collisions_in_block("block-1", 0).unwrap().contains(&("m-t".to_string(), "raised".to_string(), 41)));
    }

    #[test]
    fn adding_says_whether_a_row_was_recorded() {
        let s = store();
        assert!(s.jekt_waiting_add(&new("Beeb", "m-1", "Drone", "AgentY"), 1_000).unwrap());
        assert!(!s.jekt_waiting_add(&new("Beeb", "m-1", "Drone", "AgentY"), 1_500).unwrap(), "the second delivery recorded nothing");
    }

    #[test]
    fn a_second_delivery_never_reopens_a_decided_message() {
        let s = store();
        add(&s, "m-1", 1_000);
        s.jekt_waiting_decide("beeb", "m-1", WaitState::Dismissed, "agenty", 1_100).unwrap();
        add(&s, "m-1", 1_500);
        let row = s.jekt_waiting_get("beeb", "m-1").unwrap().unwrap();
        assert_eq!((row.state, row.arrived_at), (WaitState::Dismissed, 1_000));
    }

    #[test]
    fn a_lead_sees_only_what_waits_for_it() {
        let s = store();
        add(&s, "m-2", 2_000);
        add(&s, "m-1", 1_000);
        s.jekt_waiting_add(&new("other", "m-3", "drone", "agentx"), 1_500).unwrap();
        add(&s, "m-4", 3_000);
        s.jekt_waiting_decide("beeb", "m-4", WaitState::Raised, "agenty", 3_100).unwrap();
        let ids: Vec<String> = s.jekt_waiting_for_lead("AgentY").unwrap().into_iter().map(|r| r.msg_id).collect();
        assert_eq!(ids, ["m-1", "m-2"], "oldest first; neither another lead's nor a decided one");
    }

    #[test]
    fn a_message_unanswered_for_the_wait_is_overdue_and_a_decided_one_never_is() {
        let s = store();
        add(&s, "m-1", 1_000);
        add(&s, "m-2", 2_000);
        add(&s, "m-3", 1_000);
        s.jekt_waiting_decide("beeb", "m-3", WaitState::Confirmed, "agenty", 1_100).unwrap();
        let overdue = |now: i64| s.jekt_waiting_overdue(now, 1_800).unwrap().into_iter().map(|r| r.msg_id).collect::<Vec<_>>();
        assert!(overdue(2_799).is_empty(), "not yet 30 minutes");
        assert_eq!(overdue(2_800), ["m-1"], "30 minutes to the second");
        assert_eq!(overdue(3_800), ["m-1", "m-2"]);
    }

    #[test]
    fn a_decided_row_is_kept_for_a_week_and_a_waiting_one_is_never_removed() {
        let s = store();
        add(&s, "decided", 1_000);
        add(&s, "waiting", 1_000);
        s.jekt_waiting_decide("beeb", "decided", WaitState::Dismissed, "agenty", 1_100).unwrap();
        add(&s, "later", 1_100 + KEEP_DECIDED_SECS - 1);
        assert!(s.jekt_waiting_get("beeb", "decided").unwrap().is_some());
        add(&s, "later-still", 1_100 + KEEP_DECIDED_SECS);
        assert!(s.jekt_waiting_get("beeb", "decided").unwrap().is_none());
        assert!(s.jekt_waiting_get("beeb", "waiting").unwrap().is_some());
    }
}
