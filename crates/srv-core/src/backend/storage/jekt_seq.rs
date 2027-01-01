// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The numbers this machine gave the messages of its conversations (Jekt 2.1, section 5.1), kept across a restart so a number is never
//! reused while a receiver may remember the conversation.
//!
//! Rows live in `db_jekt_seq`, created on first use without a schema bump (like `db_jekt_outbox`): additive, and reversible by dropping the
//! table. A row is one conversation: the number the next message takes, and the last message given a number (so a message asked for again,
//! as when it is sent to a second candidate for the same agent, gets the number it already has and no number is lost).

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_jekt_seq (
        conversation TEXT NOT NULL PRIMARY KEY,
        next         INTEGER NOT NULL,
        last_msg     TEXT NOT NULL,
        last_seq     INTEGER NOT NULL,
        updated_at   INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS db_jekt_seq_msg (
        msg_id       TEXT NOT NULL PRIMARY KEY,
        conversation TEXT NOT NULL,
        seq          INTEGER NOT NULL,
        given_at     INTEGER NOT NULL
    );";

/// How long the number given to a message is remembered, for the message to be asked for again (a second candidate for the same agent).
const REMEMBER_MSG_SECS: i64 = 24 * 60 * 60;

/// A conversation nothing was sent in for this long is forgotten: a receiver forgets it after an hour, so its next number may start again.
pub const FORGET_AFTER_SECS: i64 = 7 * 24 * 60 * 60;

/// The most a number may be (section 3): past it the counter is not used and the conversation needs a new thread.
const MAX_SEQ: u64 = (1 << 53) - 1;

impl Store {
    /// The number of message `msg` in `conversation` at `now`: the next one, or the one `msg` already has (it is asked for again by each
    /// candidate for the agent, and other messages may have been numbered in between). `None` when the counter is spent. The flag says
    /// whether this call took the number fresh: only a fresh number may be given back ([`jekt_seq_give_back`]) when the message
    /// carrying it was never made — one an earlier candidate already put on a made message must stay with `msg`.
    pub fn jekt_seq_take(&self, conversation: &str, msg: &str, now: i64) -> Result<Option<(u64, bool)>, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let tx = conn.transaction()?;
        let kept: Option<(i64, String, i64)> = match tx.query_row(
            "SELECT next, last_msg, last_seq FROM db_jekt_seq WHERE conversation = ?1",
            params![conversation],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ) {
            Ok(row) => Some(row),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        let given: Option<i64> = match tx.query_row(
            "SELECT seq FROM db_jekt_seq_msg WHERE msg_id = ?1 AND conversation = ?2",
            params![msg, conversation],
            |r| r.get(0),
        ) {
            Ok(seq) => Some(seq),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        if let Some(seq) = given {
            return Ok(u64::try_from(seq).ok().filter(|n| *n >= 1).map(|n| (n, false)));
        }
        // The per-message table starts empty on an upgraded store (`db_jekt_seq` predates it): the
        // conversation's last message is still named there, so a retry of it keeps its number.
        if let Some((_, last_msg, last_seq)) = &kept {
            if last_msg == msg {
                tx.execute("INSERT OR REPLACE INTO db_jekt_seq_msg (msg_id, conversation, seq, given_at) VALUES (?1, ?2, ?3, ?4)", params![msg, conversation, last_seq, now])?;
                tx.commit()?;
                return Ok(u64::try_from(*last_seq).ok().filter(|n| *n >= 1).map(|n| (n, false)));
            }
        }
        let seq = kept.as_ref().map_or(1, |(next, ..)| u64::try_from(*next).unwrap_or(0));
        if seq == 0 || seq > MAX_SEQ {
            return Ok(None);
        }
        let next = i64::try_from(seq + 1).unwrap_or(i64::MAX);
        tx.execute(
            "INSERT OR REPLACE INTO db_jekt_seq (conversation, next, last_msg, last_seq, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![conversation, next, msg, seq as i64, now],
        )?;
        tx.execute("INSERT OR REPLACE INTO db_jekt_seq_msg (msg_id, conversation, seq, given_at) VALUES (?1, ?2, ?3, ?4)", params![msg, conversation, seq as i64, now])?;
        tx.execute("DELETE FROM db_jekt_seq_msg WHERE given_at < ?1", params![now - REMEMBER_MSG_SECS])?;
        tx.execute("DELETE FROM db_jekt_seq WHERE updated_at < ?1", params![now - FORGET_AFTER_SECS])?;
        tx.commit()?;
        Ok(Some((seq, true)))
    }

    /// Give back the number `seq` taken for `msg` in `conversation`, because the message carrying it was never made
    /// (its envelope could not be built): the number must not be burned, or the receiver waits out its ordering
    /// timeout for a number that will never arrive. The per-message record goes, so a retry of `msg` is numbered
    /// afresh; and when no later message has been numbered since, the counter steps back so the next message takes
    /// `seq`. When one has, the gap stands (that number is with a message already made) and only `msg`'s record goes.
    pub fn jekt_seq_give_back(&self, conversation: &str, msg: &str, seq: u64) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM db_jekt_seq_msg WHERE msg_id = ?1 AND conversation = ?2 AND seq = ?3", params![msg, conversation, seq as i64])?;
        // Step the counter back only when `seq` was the last number taken: `next` is still `seq + 1` and the last
        // message named is `msg`. The last-message columns name no message afterwards (empty, zero), which no real
        // message id matches.
        if let Ok(next) = i64::try_from(seq + 1) {
            tx.execute(
                "UPDATE db_jekt_seq SET next = ?1, last_msg = '', last_seq = 0 WHERE conversation = ?2 AND next = ?3 AND last_msg = ?4",
                params![seq as i64, conversation, next, msg],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_count_from_one_in_each_conversation_and_a_message_asked_for_again_keeps_its_number() {
        let store = Store::open_in_memory().unwrap();
        let t = 1_790_000_000;
        assert_eq!(store.jekt_seq_take("a>b#", "msg-1", t).unwrap(), Some((1, true)), "taken fresh");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-1", t + 1).unwrap(), Some((1, false)), "the same message, a second candidate: not fresh, so its number may not be given back");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-2", t + 2).unwrap(), Some((2, true)));
        assert_eq!(store.jekt_seq_take("a>b#", "msg-3", t + 3).unwrap(), Some((3, true)));
        assert_eq!(store.jekt_seq_take("a>b#", "msg-3", t + 4).unwrap(), Some((3, false)));
        assert_eq!(store.jekt_seq_take("a>b#", "msg-1", t + 4).unwrap(), Some((1, false)), "a message keeps its number whatever was numbered after it");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-2", t + 4).unwrap(), Some((2, false)));
        assert_eq!(store.jekt_seq_take("a>c#", "msg-4", t + 5).unwrap(), Some((1, true)), "another conversation counts by itself");
        assert_eq!(store.jekt_seq_take("a>b#t1", "msg-5", t + 6).unwrap(), Some((1, true)), "so does another thread");
    }

    #[test]
    fn a_message_numbered_before_the_per_message_table_keeps_its_number() {
        let store = Store::open_in_memory().unwrap();
        let t = 1_790_000_000;
        // A pre-upgrade store: `db_jekt_seq` holds msg-1 at 1 with next=2; the per-message table is empty.
        {
            let mut conn = store.conn.lock().unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            conn.execute("INSERT INTO db_jekt_seq (conversation, next, last_msg, last_seq, updated_at) VALUES ('a>b#', 2, 'msg-1', 1, ?1)", params![t]).unwrap();
        }
        assert_eq!(store.jekt_seq_take("a>b#", "msg-1", t + 1).unwrap(), Some((1, false)), "the pre-upgrade last message keeps its number, not the stored next");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-2", t + 2).unwrap(), Some((2, true)), "the next new message takes the stored next");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-1", t + 3).unwrap(), Some((1, false)));
    }

    #[test]
    fn a_number_given_back_before_another_was_taken_is_taken_again_and_a_later_give_back_leaves_no_gap_in_what_was_made() {
        let store = Store::open_in_memory().unwrap();
        let t = 1_790_000_000;
        assert_eq!(store.jekt_seq_take("a>b#", "msg-1", t).unwrap(), Some((1, true)));
        store.jekt_seq_give_back("a>b#", "msg-1", 1).unwrap();
        assert_eq!(store.jekt_seq_take("a>b#", "msg-2", t + 1).unwrap(), Some((1, true)), "the given-back number is taken again, not burned");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-3", t + 2).unwrap(), Some((2, true)));
        // msg-2's number already went out on a made message: giving it back now cannot step the counter over msg-3,
        // and msg-3 keeps its number; only msg-2's own record goes, so its retry is numbered afresh.
        store.jekt_seq_give_back("a>b#", "msg-2", 1).unwrap();
        assert_eq!(store.jekt_seq_take("a>b#", "msg-3", t + 3).unwrap(), Some((2, false)), "a made message keeps its number");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-4", t + 4).unwrap(), Some((3, true)), "the counter never goes back over a taken number");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-2", t + 5).unwrap(), Some((4, true)), "the given-back message is numbered afresh on its retry");
        // A give-back naming the wrong number changes nothing.
        store.jekt_seq_give_back("a>b#", "msg-4", 99).unwrap();
        assert_eq!(store.jekt_seq_take("a>b#", "msg-4", t + 6).unwrap(), Some((3, false)));
    }

    #[test]
    fn a_conversation_idle_for_a_week_starts_again() {
        let store = Store::open_in_memory().unwrap();
        let t = 1_790_000_000;
        assert_eq!(store.jekt_seq_take("a>b#", "msg-1", t).unwrap(), Some((1, true)));
        assert_eq!(store.jekt_seq_take("a>b#", "msg-2", t + 10).unwrap(), Some((2, true)));
        assert_eq!(store.jekt_seq_take("x>y#", "msg-3", t + FORGET_AFTER_SECS + 100).unwrap(), Some((1, true)), "any put clears the idle ones");
        assert_eq!(store.jekt_seq_take("a>b#", "msg-4", t + FORGET_AFTER_SECS + 101).unwrap(), Some((1, true)));
    }
}
