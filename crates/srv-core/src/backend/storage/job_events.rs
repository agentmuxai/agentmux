// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Which events a job has heard of (docs/specs/SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md §3.7): delivery is at least
//! once, so a source may name the same event twice, and the job's `(job_id, event_id)` here is what turns the second
//! into nothing. It sits beside the run ledger, in the identity store every channel and version on this computer
//! shares, so two instances sharing a job don't both start a run for one event.
//!
//! The id table keeps only the id. The event's data is kept apart, per run, in `db_job_event_inputs`, for as long as
//! the run may still need it: while it waits out a delay or its turn, and across a retry. The run's end (or [`KEEP_MS`])
//! lets it go. A job forgets an id after [`KEEP_MS`]: a source that repeats an id after that is a new event. A poll job's
//! ids ([`POLL_PREFIX`]) are its memory of a list, so only the job's own look forgets them ([`Store::job_poll_looked`]): it
//! knows what is still there, also after a stop longer than that.

use rusqlite::{params, OptionalExtension};

use super::store::Store;
use super::StoreError;

/// The table, created on every open of the identity store, with no schema version bump.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_job_trigger_events (
        job_id    TEXT NOT NULL,
        event_id  TEXT NOT NULL,
        run_id    TEXT NOT NULL DEFAULT '',
        at_ms     INTEGER NOT NULL,
        PRIMARY KEY (job_id, event_id)
    );
    CREATE INDEX IF NOT EXISTS idx_ids_job_trigger_events_at ON db_job_trigger_events(at_ms);
    CREATE TABLE IF NOT EXISTS db_job_event_inputs (
        run_id  TEXT PRIMARY KEY,
        job_id  TEXT NOT NULL,
        input   TEXT NOT NULL,
        at_ms   INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_ids_job_event_inputs_at ON db_job_event_inputs(at_ms);";

/// Columns added to `db_job_trigger_events` after its first shape, run on every open with [`SCHEMA`] (a table an earlier
/// build created gains them; a default needs no schema version bump). `seen_ms` is the last time a look saw the event
/// again ([`Store::job_event_touch`]): the sweep keeps an id until a week after the later of `at_ms` and `seen_ms`, while
/// `at_ms` stays the time the job heard it, which is what the hourly limit counts.
pub(crate) const COLUMNS: [&str; 1] = ["ALTER TABLE db_job_trigger_events ADD COLUMN seen_ms INTEGER NOT NULL DEFAULT 0"];

/// How long a job remembers an event id.
pub const KEEP_MS: i64 = 7 * 24 * 3600 * 1000;
/// How long a run's input is kept, from the event: a run may be held back by a delay of up to a week and then wait
/// further for its turn, so its input outlives the id by that week.
pub const INPUT_KEEP_MS: i64 = 2 * KEEP_MS;

/// What the id of a poll job's item, and of its first look, starts with.
pub const POLL_PREFIX: &str = "poll:";

/// The ids of one poll job neither heard nor seen again since a time.
const FORGET_POLL_IDS: &str =
    "DELETE FROM db_job_trigger_events WHERE job_id = ?1 AND substr(event_id, 1, length(?2)) = ?2 AND MAX(at_ms, seen_ms) < ?3";

/// Moves an event's last look forward, never back.
const TOUCH: &str = "UPDATE db_job_trigger_events SET seen_ms = ?3 WHERE job_id = ?1 AND event_id = ?2 AND MAX(at_ms, seen_ms) < ?3";

impl Store {
    /// Record that `job_id` heard of `event_id` now, for run `run_id`. `Ok(true)` the first time, `Ok(false)` when it
    /// already had: another delivery of the same event, here or in another instance.
    pub fn job_event_claim(&self, job_id: &str, event_id: &str, run_id: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            "INSERT OR IGNORE INTO db_job_trigger_events (job_id, event_id, run_id, at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![job_id, event_id, run_id, now_ms],
        )?;
        Ok(n > 0)
    }

    /// Claim `marker` and every id in `ids` for `job_id` in one transaction, with no run (they are noted, not started).
    /// `Ok(true)` when the marker was new: all of them are claimed, and nobody sees the marker without them.
    /// `Ok(false)` when the marker was already there: nothing is written, so a half-finished first look elsewhere
    /// (another instance, or a crash) is not completed here as if it were this one's.
    pub fn job_event_claim_baseline(&self, job_id: &str, marker: &str, ids: &[String], now_ms: i64) -> Result<bool, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let first = tx.execute("INSERT OR IGNORE INTO db_job_trigger_events (job_id, event_id, run_id, at_ms) VALUES (?1, ?2, '', ?3)", params![job_id, marker, now_ms])? > 0;
        if !first {
            return Ok(false);
        }
        for id in ids {
            tx.execute("INSERT OR IGNORE INTO db_job_trigger_events (job_id, event_id, run_id, at_ms) VALUES (?1, ?2, '', ?3)", params![job_id, id, now_ms])?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Forget that `job_id` heard `event_id`, so a source that offers it again is heard anew.
    pub fn job_event_forget(&self, job_id: &str, event_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_job_trigger_events WHERE job_id = ?1 AND event_id = ?2", params![job_id, event_id])?;
        Ok(())
    }

    /// Whether `job_id` has `event_id` on record.
    pub fn job_event_heard(&self, job_id: &str, event_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM db_job_trigger_events WHERE job_id = ?1 AND event_id = ?2",
            params![job_id, event_id],
            |r| r.get::<_, i64>(0),
        )? > 0)
    }

    /// Note that `job_id` saw `event_id` again at `now_ms`, so the retention sweep keeps it a week from now. The time
    /// the job heard it (`at_ms`) is left alone, so a touch neither makes the row an event the job admitted nor counts it
    /// again toward the hourly limit. `Ok(true)` when it moved.
    pub fn job_event_touch(&self, job_id: &str, event_id: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(TOUCH, params![job_id, event_id, now_ms])?;
        Ok(n > 0)
    }

    /// Poll job `job_id` looked at `now_ms` and `event_ids` are still there: each is seen again ([`Self::job_event_touch`];
    /// one it never heard of is left out), and then its ids not seen for [`KEEP_MS`] are forgotten. One transaction, so
    /// nothing is forgotten that this look found.
    pub fn job_poll_looked(&self, job_id: &str, event_ids: &[String], now_ms: i64) -> Result<(), StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        for event_id in event_ids {
            tx.execute(TOUCH, params![job_id, event_id, now_ms])?;
        }
        tx.execute(FORGET_POLL_IDS, params![job_id, POLL_PREFIX, now_ms - KEEP_MS])?;
        tx.commit()?;
        Ok(())
    }

    /// Forget every job's ids neither heard nor seen again since `before_ms`, but not a poll job's. How many went.
    pub fn job_events_forget_before(&self, before_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            "DELETE FROM db_job_trigger_events WHERE MAX(at_ms, seen_ms) < ?1 AND substr(event_id, 1, length(?2)) != ?2",
            params![before_ms, POLL_PREFIX],
        )?)
    }

    /// The jobs with a poll id neither heard nor seen again since `before_ms`.
    pub fn job_polls_unseen_since(&self, before_ms: i64) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT job_id FROM db_job_trigger_events WHERE MAX(at_ms, seen_ms) < ?1 AND substr(event_id, 1, length(?2)) = ?2",
        )?;
        let ids = stmt.query_map(params![before_ms, POLL_PREFIX], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }

    /// Forget the poll ids of `job_id`, a job that is gone, neither heard nor seen again since `before_ms`. How many went.
    pub fn job_poll_forget_before(&self, job_id: &str, before_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(FORGET_POLL_IDS, params![job_id, POLL_PREFIX, before_ms])?)
    }

    /// Let go of the inputs kept before `before_ms` (event time). How many went. A run still waiting that long after
    /// its event has lost its input, and says so when it starts.
    pub fn job_event_inputs_forget_before(&self, before_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("DELETE FROM db_job_event_inputs WHERE at_ms < ?1", params![before_ms])?)
    }

    /// Keep `input` (what the graph reads as `{{trigger.*}}`) for run `run_id`.
    pub fn job_event_input_put(&self, run_id: &str, job_id: &str, input: &serde_json::Value, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO db_job_event_inputs (run_id, job_id, input, at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![run_id, job_id, input.to_string(), now_ms],
        )?;
        Ok(())
    }

    /// The input kept for run `run_id`, if any.
    pub fn job_event_input_get(&self, run_id: &str) -> Result<Option<serde_json::Value>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let text: Option<String> =
            conn.query_row("SELECT input FROM db_job_event_inputs WHERE run_id = ?1", params![run_id], |r| r.get(0)).optional()?;
        Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
    }

    /// Let go of the input of run `run_id`.
    pub fn job_event_input_drop(&self, run_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_job_event_inputs WHERE run_id = ?1", params![run_id])?;
        Ok(())
    }

    /// Hand the input of run `from` to run `to` (a retry takes over the event of the attempt before it).
    pub fn job_event_input_carry(&self, from: &str, to: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_job_event_inputs SET run_id = ?2 WHERE run_id = ?1", params![from, to])?;
        Ok(())
    }

    /// An event the job heard of but did not start a run for (a skip, a cap, the rate limit): it stays heard, so a
    /// repeat of it is nothing, but it no longer counts as one the job admitted.
    pub fn job_event_unadmit(&self, job_id: &str, event_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_job_trigger_events SET run_id = '' WHERE job_id = ?1 AND event_id = ?2", params![job_id, event_id])?;
        Ok(())
    }

    /// How many events `job_id` admitted (started or queued a run for) since `since_ms`.
    pub fn job_events_since(&self, job_id: &str, since_ms: i64) -> Result<i64, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM db_job_trigger_events WHERE job_id = ?1 AND at_ms >= ?2 AND run_id != ''",
            params![job_id, since_ms],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn().lock().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        crate::backend::storage::migrations::apply_additive_columns(&conn, COLUMNS).unwrap();
        drop(conn);
        store
    }

    #[test]
    fn an_event_id_is_new_once_per_job() {
        let s = store();
        assert!(s.job_event_claim("job-a", "e1", "run-1", 100).unwrap());
        assert!(!s.job_event_claim("job-a", "e1", "run-2", 200).unwrap(), "the same event again is nothing");
        assert!(s.job_event_claim("job-a", "e2", "run-3", 300).unwrap());
        assert!(s.job_event_claim("job-b", "e1", "run-4", 400).unwrap(), "another job hears the same id as new");
    }

    #[test]
    fn a_baseline_claims_the_marker_and_every_id_together_or_nothing() {
        let s = store();
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|x| x.to_string()).collect();
        assert!(s.job_event_claim_baseline("job-a", "marker", &ids, 100).unwrap());
        for id in &ids {
            assert!(!s.job_event_claim("job-a", id, "", 200).unwrap(), "{id} was claimed with the marker");
        }
        assert_eq!(s.job_events_since("job-a", 0).unwrap(), 0, "noted, not started: none count as admitted");
        assert!(!s.job_event_claim_baseline("job-a", "marker", &ids, 300).unwrap(), "the second first look is not one");

        // A marker with items unclaimed (another instance mid-way, or a crash): this one writes nothing.
        assert!(s.job_event_claim("job-b", "marker", "", 100).unwrap());
        assert!(!s.job_event_claim_baseline("job-b", "marker", &ids, 200).unwrap());
        for id in &ids {
            assert!(s.job_event_claim("job-b", id, "run-x", 300).unwrap(), "{id} is still unclaimed: a baseline that did not run wrote nothing");
        }
    }

    #[test]
    fn touching_an_id_keeps_it_through_the_sweep_without_making_it_an_admitted_event() {
        let s = store();
        assert!(s.job_event_claim("job-a", "marker", "", 100).unwrap());
        assert!(s.job_event_touch("job-a", "marker", 500).unwrap());
        assert!(!s.job_event_touch("job-a", "marker", 400).unwrap(), "never backwards");
        assert!(!s.job_event_touch("job-a", "nothing", 500).unwrap());
        assert_eq!(s.job_events_forget_before(300).unwrap(), 0, "it was touched, so it is not old");
        assert_eq!(s.job_events_since("job-a", 0).unwrap(), 0, "a marker with no run is not an admitted event");
        assert!(!s.job_event_claim("job-a", "marker", "", 600).unwrap());
    }

    #[test]
    fn touching_an_old_admitted_event_does_not_count_it_again_toward_the_hour() {
        // An expect's gap, heard days ago and admitted (it started a run), is seen again now and touched to keep it.
        let s = store();
        let hour = 3_600_000;
        let day = 24 * hour;
        let now = 10 * day;
        assert!(s.job_event_claim("job-a", "gap-old", "run-1", now - 3 * day).unwrap());
        assert!(s.job_event_touch("job-a", "gap-old", now).unwrap());
        assert_eq!(s.job_events_since("job-a", now - hour).unwrap(), 0, "the touch is not an event admitted this hour");

        // The watched job recovers, then a new gap opens within the hour: with a limit of one an hour it is the first.
        assert!(s.job_event_claim("job-a", "gap-new", "run-2", now + 20 * 60_000).unwrap());
        assert_eq!(s.job_events_since("job-a", now + 20 * 60_000 - hour).unwrap(), 1, "only the new gap counts");

        // The touch still keeps the old gap's id past the week from when it was heard.
        assert_eq!(s.job_events_forget_before(now - 1).unwrap(), 0);
        assert!(!s.job_event_claim("job-a", "gap-old", "run-3", now + hour).unwrap(), "still heard: the same gap is nothing");
        assert_eq!(s.job_events_forget_before(now + 1).unwrap(), 1, "a week after the last look it goes");
    }

    #[test]
    fn the_seen_column_is_added_to_a_table_an_earlier_build_made() {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn().lock().unwrap();
        conn.execute_batch(
            "CREATE TABLE db_job_trigger_events (job_id TEXT NOT NULL, event_id TEXT NOT NULL, run_id TEXT NOT NULL DEFAULT '', \
             at_ms INTEGER NOT NULL, PRIMARY KEY (job_id, event_id));
             INSERT INTO db_job_trigger_events VALUES ('job-a', 'e1', 'run-1', 100);",
        )
        .unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        crate::backend::storage::migrations::apply_additive_columns(&conn, COLUMNS).unwrap();
        crate::backend::storage::migrations::apply_additive_columns(&conn, COLUMNS).unwrap();
        drop(conn);
        assert!(store.job_event_touch("job-a", "e1", 500).unwrap());
        assert_eq!(store.job_events_since("job-a", 200).unwrap(), 0, "the old row keeps its own time");
        assert_eq!(store.job_events_forget_before(300).unwrap(), 0);
    }

    #[test]
    fn a_job_forgets_old_ids_and_counts_recent_ones() {
        let s = store();
        for (i, at) in [100, 200, 300].into_iter().enumerate() {
            assert!(s.job_event_claim("job-a", &format!("e{i}"), "r", at).unwrap());
        }
        assert_eq!(s.job_events_since("job-a", 200).unwrap(), 2);
        assert_eq!(s.job_events_forget_before(250).unwrap(), 2);
        assert_eq!(s.job_events_since("job-a", 0).unwrap(), 1);
        assert!(s.job_event_claim("job-a", "e0", "r", 400).unwrap(), "a forgotten id is a new event");
    }

    #[test]
    fn a_poll_jobs_ids_go_by_its_own_look_and_not_by_the_general_sweep() {
        let s = store();
        let late = 2 * KEEP_MS;
        for (job, id) in [("job-a", "poll:tasks:1"), ("job-a", "poll:tasks:2"), ("job-a", "e1"), ("job-b", "poll:tasks:1")] {
            assert!(s.job_event_claim(job, id, "", 100).unwrap());
        }
        assert_eq!(s.job_events_forget_before(late).unwrap(), 1, "only the id that is not a poll's");
        assert_eq!(s.job_polls_unseen_since(late).unwrap().len(), 2);

        s.job_poll_looked("job-a", &["poll:tasks:1".to_string()], late).unwrap();
        assert!(!s.job_event_claim("job-a", "poll:tasks:1", "", late).unwrap(), "still on the list: still known");
        assert!(s.job_event_claim("job-a", "poll:tasks:2", "", late).unwrap(), "gone from the list for longer than ids are kept");
        assert_eq!(s.job_polls_unseen_since(late).unwrap(), ["job-b"], "another job's ids are left to that job");
        assert_eq!(s.job_poll_forget_before("job-b", late).unwrap(), 1);
    }

    #[test]
    fn an_unadmitted_event_stays_heard_but_is_not_counted() {
        let s = store();
        assert!(s.job_event_claim("job-a", "e1", "run-1", 100).unwrap());
        assert!(s.job_event_claim("job-a", "e2", "run-2", 110).unwrap());
        s.job_event_unadmit("job-a", "e2").unwrap();
        assert_eq!(s.job_events_since("job-a", 0).unwrap(), 1, "only the admitted one counts");
        assert!(!s.job_event_claim("job-a", "e2", "run-3", 120).unwrap(), "but it is still heard: a repeat is nothing");
    }

    #[test]
    fn an_input_is_kept_per_run_carried_dropped_and_forgotten_with_age() {
        let s = store();
        let input = serde_json::json!({ "outcome": "failed", "n": 3 });
        s.job_event_input_put("run-1", "job-a", &input, 100).unwrap();
        assert_eq!(s.job_event_input_get("run-1").unwrap(), Some(input.clone()));
        assert_eq!(s.job_event_input_get("run-2").unwrap(), None);

        s.job_event_input_carry("run-1", "run-2").unwrap();
        assert_eq!((s.job_event_input_get("run-1").unwrap(), s.job_event_input_get("run-2").unwrap()), (None, Some(input)));

        s.job_event_input_drop("run-2").unwrap();
        assert_eq!(s.job_event_input_get("run-2").unwrap(), None);

        s.job_event_input_put("old", "job-a", &serde_json::json!({}), 100).unwrap();
        s.job_event_input_put("new", "job-a", &serde_json::json!({}), 900).unwrap();
        s.job_events_forget_before(500).unwrap();
        assert_eq!(s.job_event_input_get("old").unwrap().is_some(), true, "forgetting ids does not take an input a run may still need");
        s.job_event_inputs_forget_before(500).unwrap();
        assert_eq!((s.job_event_input_get("old").unwrap(), s.job_event_input_get("new").unwrap().is_some()), (None, true));
    }
}
