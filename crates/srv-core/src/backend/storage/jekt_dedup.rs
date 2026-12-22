// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The dedup record of a Jekt v2 message this machine took (Jekt 2.1, section 4.4), kept across a restart: the state it
//! reached, the digest of what was said, and which attempts were answered. A copy of the message is answered from it.
//!
//! Rows live in `db_jekt_dedup`, created on first use without a schema bump (like `db_jekt_seen`): additive, and reversible
//! by dropping the table. A row lives until its `kept_until`; the rows past it are removed whenever one is written.

use jekt_core::receipt::State;
use jekt_core::reliable::DedupRecord;
use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_jekt_dedup (
        source      TEXT NOT NULL,
        target      TEXT NOT NULL,
        msg_id      TEXT NOT NULL,
        digest      TEXT NOT NULL,
        first_env   TEXT NOT NULL,
        state       TEXT NOT NULL,
        reason      TEXT,
        expires     INTEGER,
        kept_until  INTEGER NOT NULL,
        answers     INTEGER NOT NULL,
        answered    TEXT NOT NULL,
        PRIMARY KEY (source, target, msg_id)
    );";

fn state_text(state: State) -> &'static str {
    match state {
        State::Accepted => "accepted",
        State::Delivered => "delivered",
        State::Refused => "refused",
        State::Expired => "expired",
    }
}

fn state_of(text: &str) -> Option<State> {
    Some(match text {
        "accepted" => State::Accepted,
        "delivered" => State::Delivered,
        "refused" => State::Refused,
        "expired" => State::Expired,
        _ => return None,
    })
}

impl Store {
    /// The record of the message `msg_id` from `source` to `target`, if one is kept and still live at `now`.
    pub fn jekt_dedup_get(&self, source: &str, target: &str, msg_id: &str, now: i64) -> Result<Option<DedupRecord>, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let row = conn.query_row(
            "SELECT digest, first_env, state, reason, expires, kept_until, answers, answered FROM db_jekt_dedup
             WHERE source = ?1 AND target = ?2 AND msg_id = ?3 AND kept_until >= ?4",
            params![source.to_lowercase(), target.to_lowercase(), msg_id, now],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        );
        let (digest, first_env, state, reason, expires, kept_until, answers, answered) = match row {
            Ok(row) => row,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let Some(state) = state_of(&state) else { return Ok(None) };
        Ok(Some(DedupRecord {
            digest,
            first_env,
            state,
            reason,
            expires,
            kept_until,
            answers: u32::try_from(answers).unwrap_or(u32::MAX),
            answered: serde_json::from_str(&answered).unwrap_or_default(),
        }))
    }

    /// Keep `record` for the message `msg_id` from `source` to `target`, replacing what was kept, and remove the rows that ran
    /// out at `now`.
    pub fn jekt_dedup_put(&self, source: &str, target: &str, msg_id: &str, record: &DedupRecord, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT OR REPLACE INTO db_jekt_dedup
             (source, target, msg_id, digest, first_env, state, reason, expires, kept_until, answers, answered)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                source.to_lowercase(),
                target.to_lowercase(),
                msg_id,
                record.digest,
                record.first_env,
                state_text(record.state),
                record.reason,
                record.expires,
                record.kept_until,
                i64::from(record.answers),
                serde_json::to_string(&record.answered).unwrap_or_else(|_| "[]".to_string()),
            ],
        )?;
        conn.execute("DELETE FROM db_jekt_dedup WHERE kept_until < ?1", params![now])?;
        Ok(())
    }

    /// How many records are kept and live at `now`.
    pub fn jekt_dedup_count(&self, now: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(SCHEMA)?;
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM db_jekt_dedup WHERE kept_until >= ?1", params![now], |r| r.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(state: State) -> DedupRecord {
        DedupRecord::new(state, "digest-1", "env-1", Some(5_000), 1_000, 1_260)
    }

    #[test]
    fn a_record_comes_back_as_it_was_kept_and_only_while_live() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.jekt_dedup_get("Agentx", "agenty", "m-1", 1_000).unwrap(), None);
        let mut r = record(State::Accepted);
        r.note_answer("env-2");
        s.jekt_dedup_put("Agentx", "agenty", "m-1", &r, 1_000).unwrap();
        assert_eq!(s.jekt_dedup_get("agentx", "AGENTY", "m-1", 1_000).unwrap(), Some(r.clone()), "names are lower case");
        assert!(s.jekt_dedup_get("agentx", "agenty", "m-1", r.kept_until).unwrap().is_some());
        assert_eq!(s.jekt_dedup_get("agentx", "agenty", "m-1", r.kept_until + 1).unwrap(), None);
        assert_eq!(s.jekt_dedup_get("agentz", "agenty", "m-1", 1_000).unwrap(), None, "a record is for one sender, target and id");
    }

    #[test]
    fn a_record_that_is_put_again_replaces_the_first_and_the_ones_that_ran_out_go() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_dedup_put("a", "b", "m-1", &record(State::Accepted), 1_000).unwrap();
        s.jekt_dedup_put("a", "b", "m-1", &record(State::Delivered), 1_001).unwrap();
        assert_eq!(s.jekt_dedup_get("a", "b", "m-1", 1_001).unwrap().unwrap().state, State::Delivered);
        s.jekt_dedup_put("a", "b", "m-2", &record(State::Delivered), 1_001).unwrap();
        assert_eq!(s.jekt_dedup_count(1_001).unwrap(), 2);
        s.jekt_dedup_put("a", "b", "m-3", &DedupRecord::new(State::Delivered, "digest-3", "env-3", Some(100_000), 99_999, 1_260), 99_999).unwrap();
        assert_eq!(s.jekt_dedup_count(99_999).unwrap(), 1, "the rows past their time were removed");
    }

    #[test]
    fn a_refusal_keeps_its_reason() {
        let s = Store::open_in_memory().unwrap();
        let mut r = record(State::Refused);
        r.reason = Some("not_permitted".to_string());
        s.jekt_dedup_put("a", "b", "m-1", &r, 1_000).unwrap();
        assert_eq!(s.jekt_dedup_get("a", "b", "m-1", 1_000).unwrap().unwrap().reason.as_deref(), Some("not_permitted"));
    }
}
