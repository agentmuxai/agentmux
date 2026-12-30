// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How long what a drone run read is kept (SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11 §3.3, G17). The bodies (state
//! values, trigger payloads, step and run output, API responses) can hold a log with a leaked token or personal data,
//! so once a run has been over for [`BODIES_KEPT_MS`] each is replaced by its hash and size. The run's row, its steps'
//! outcomes, times and costs, and the hashes stay. Such a run can be read but not replayed. Removing cannot be undone,
//! so the clock is checked first ([`Store::drone_run_bodies_sweep`]).

use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::backend::jobs::DRONE_STATUS_INTERRUPTED;
use crate::backend::storage::error::StoreError;
use crate::backend::storage::store::Store;

/// How long after a run ends its bodies are kept: 30 days.
pub const BODIES_KEPT_MS: i64 = 30 * 24 * 3_600_000;

/// The kind of a checkpoint row whose body was removed: what is left in it is the body's hash and size.
pub const DROPPED_KIND: &str = "dropped";

const MARK: &str = "[removed 30 days after the run ended: ";

/// The states a run ends in, by name: a state added later keeps its bodies until it is listed here.
const ENDED: [&str; 4] = ["done", "failed", "cancelled", DRONE_STATUS_INTERRUPTED];

/// 2025-01-01: a run's time before this was written by a clock that was wrong, so it says nothing about its age.
const EARLIEST_MS: i64 = 1_735_689_600_000;

/// How long a clock that reads far past what AgentMux last saw must go on reading so before it is believed. A little
/// under a day, so that the next daily sweep is enough.
const CLOCK_DOUBT_MS: i64 = 23 * 3_600_000;

const CLOCK_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS db_drone_retention_clock (
        id         INTEGER PRIMARY KEY CHECK (id = 1),
        seen_ms    INTEGER NOT NULL,
        doubted_ms INTEGER NOT NULL
    );";

fn hash_of(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// What stands where `text` was.
fn mark(text: &str) -> String {
    format!(
        "{MARK}{} bytes, sha256 {}]",
        text.len(),
        hash_of(text.as_bytes())
    )
}

/// Whether `text` is exactly a [`mark`]: nothing else can pass for one and so be kept.
fn is_mark(text: &str) -> bool {
    let parts = text
        .strip_prefix(MARK)
        .and_then(|t| t.strip_suffix(']'))
        .and_then(|t| t.split_once(" bytes, sha256 "));
    parts.is_some_and(|(size, hash)| {
        !size.is_empty()
            && size.bytes().all(|b| b.is_ascii_digit())
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Whether `value` is what a sweep leaves of a step's output or error: a [`mark`], alone or beside the step's cost.
fn is_left(value: &Value) -> bool {
    match value {
        Value::String(text) => is_mark(text),
        Value::Object(o) => {
            o.len() == 2
                && o.get("cost_usd").is_some_and(Value::is_number)
                && o.get("removed")
                    .and_then(Value::as_str)
                    .is_some_and(is_mark)
        }
        _ => false,
    }
}

/// What a sweep leaves of `value`: its hash and size, and the cost it names (step costs are kept, §3.3).
fn left_of(value: &Value) -> Value {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_string);
    match value.get("cost_usd").filter(|c| c.is_number()) {
        Some(cost) => serde_json::json!({ "cost_usd": cost, "removed": mark(&text) }),
        None => Value::String(mark(&text)),
    }
}

/// `block_states` with each step's output and error replaced (an error can quote what a command printed), or `None`
/// when there is nothing to replace.
fn without_bodies(block_states: &str) -> Option<String> {
    let mut states: Value = serde_json::from_str(block_states).ok()?;
    let mut changed = false;
    for step in states.as_object_mut()?.values_mut() {
        for key in ["output", "error"] {
            let Some(body) = step.get_mut(key).filter(|b| !b.is_null() && !is_left(b)) else {
                continue;
            };
            *body = left_of(body);
            changed = true;
        }
    }
    changed.then(|| states.to_string())
}

/// Whether a run that has not ended replays `run_id` from what it said: after a restart it reads that run's checkpoints
/// again. A replay that runs its blocks for real reads nothing back.
fn replayed_by_an_unended_run(
    conn: &rusqlite::Connection,
    run_id: &str,
) -> Result<bool, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT c.body FROM db_drone_checkpoints c JOIN db_drone_runs r ON r.id = c.run_id
          WHERE c.step = 0 AND r.status NOT IN (?1, ?2, ?3, ?4)",
    )?;
    let bodies = stmt.query_map(params![ENDED[0], ENDED[1], ENDED[2], ENDED[3]], |r| {
        r.get::<_, Vec<u8>>(0)
    })?;
    for body in bodies {
        let Ok(first) = serde_json::from_slice::<Value>(&body?) else {
            continue;
        };
        let fork = &first["fork"];
        if fork["run_id"].as_str() == Some(run_id) && fork["real"].as_bool() != Some(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Store {
    /// The sweep, at `now_ms`: [`Self::drone_run_bodies_drop`] for the runs over for [`BODIES_KEPT_MS`], unless the
    /// clock cannot be believed yet, which answers `None` and removes nothing.
    ///
    /// A clock that reads more than [`BODIES_KEPT_MS`] past what AgentMux last saw would age every run at once. It is
    /// believed once it has read so for about a day, over restarts too: a computer left off for a month is swept a day
    /// later than it would be, and a clock that was wrong at one start removes nothing.
    pub fn drone_run_bodies_sweep(&self, now_ms: i64) -> Result<Option<usize>, StoreError> {
        if !self.drone_retention_clock_believed(now_ms)? {
            return Ok(None);
        }
        self.drone_run_bodies_drop(now_ms - BODIES_KEPT_MS)
            .map(Some)
    }

    fn drone_retention_clock_believed(&self, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute_batch(CLOCK_SCHEMA)?;
        let kept: Option<(i64, i64)> = conn
            .query_row(
                "SELECT seen_ms, doubted_ms FROM db_drone_retention_clock WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (seen, doubted) = match kept {
            Some(kept) => kept,
            // The first sweep: the newest time a run carries is what was last seen.
            None => {
                let newest: Option<i64> = conn.query_row(
                    "SELECT MAX(MAX(started_at, ended_at)) FROM db_drone_runs",
                    [],
                    |r| r.get(0),
                )?;
                (newest.unwrap_or(now_ms), 0)
            }
        };
        let held = doubted > 0 && (CLOCK_DOUBT_MS..=BODIES_KEPT_MS).contains(&(now_ms - doubted));
        let believed = now_ms - seen <= BODIES_KEPT_MS || held;
        let (seen, doubted) = if believed {
            (now_ms, 0)
        } else if doubted > 0 && (0..=BODIES_KEPT_MS).contains(&(now_ms - doubted)) {
            (seen, doubted)
        } else {
            (seen, now_ms)
        };
        conn.execute(
            "INSERT OR REPLACE INTO db_drone_retention_clock (id, seen_ms, doubted_ms) VALUES (1, ?1, ?2)",
            params![seen, doubted],
        )?;
        Ok(believed)
    }

    /// Replaces what the runs that ended before `ended_before_ms` read by its hash and size. A run that is going,
    /// waiting or asking what to do is left alone, whatever its times say, and so is one such a run replays. A run's age
    /// is taken from the later of its start and its end (an end can be missing, or written by a clock that was behind).
    /// Returns how many runs lost something.
    pub fn drone_run_bodies_drop(&self, ended_before_ms: i64) -> Result<usize, StoreError> {
        let ended: Vec<String> = {
            let conn = self.conn().lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT id FROM db_drone_runs WHERE status IN (?3, ?4, ?5, ?6)
                    AND MAX(started_at, ended_at) >= ?2 AND MAX(started_at, ended_at) < ?1",
            )?;
            let ids = stmt.query_map(
                params![
                    ended_before_ms,
                    EARLIEST_MS,
                    ENDED[0],
                    ENDED[1],
                    ENDED[2],
                    ENDED[3]
                ],
                |r| r.get(0),
            )?;
            ids.collect::<Result<_, _>>()?
        };
        let mut dropped = 0;
        for id in ended {
            dropped += usize::from(self.drop_bodies_of(&id)?);
        }
        Ok(dropped)
    }

    /// One run's bodies, all or none; whether it had any left. The store is locked for one run at a time.
    fn drop_bodies_of(&self, run_id: &str) -> Result<bool, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        if replayed_by_an_unended_run(&tx, run_id)? {
            return Ok(false);
        }
        let rows: Vec<(u32, Vec<u8>)> = {
            let mut stmt = tx.prepare(
                "SELECT step, body FROM db_drone_checkpoints WHERE run_id = ?1 AND kind != ?2",
            )?;
            let rows = stmt.query_map(params![run_id, DROPPED_KIND], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        for (step, body) in &rows {
            let left =
                serde_json::json!({ "sha256": hash_of(body), "size": body.len() }).to_string();
            tx.execute(
                "UPDATE db_drone_checkpoints SET kind = ?3, body = ?4 WHERE run_id = ?1 AND step = ?2",
                params![run_id, step, DROPPED_KIND, left.as_bytes()],
            )?;
        }
        let (block_states, output, error): (String, String, String) = tx.query_row(
            "SELECT block_states, output, error FROM db_drone_runs WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let left = |text: &str| (!text.is_empty() && !is_mark(text)).then(|| mark(text));
        let states_left = without_bodies(&block_states);
        let (output_left, error_left) = (left(&output), left(&error));
        let row_changes = states_left.is_some() || output_left.is_some() || error_left.is_some();
        let changed = !rows.is_empty() || row_changes;
        if row_changes {
            tx.execute(
                "UPDATE db_drone_runs SET block_states = ?2, output = ?3, error = ?4 WHERE id = ?1",
                params![
                    run_id,
                    states_left.unwrap_or(block_states),
                    output_left.unwrap_or(output),
                    error_left.unwrap_or(error)
                ],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }
}
