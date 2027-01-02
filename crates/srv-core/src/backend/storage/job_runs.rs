// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The run ledger: one row per time a job was meant to run, including the
//! times it didn't (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §3.1).
//!
//! It lives in the always-global identity store, beside the work queue, so
//! every channel and version on this computer sees one ledger. The unique
//! index on `(job_id, scheduled_for_ms)` is the slot lease: a scheduler
//! inserts its slot's row before it fires, and a second scheduler sharing the
//! job finds the slot taken and doesn't fire.
//!
//! Nothing here deletes a run: history is kept forever (§3.1, "Retention:
//! none"). A skip folded into the previous row of the same job and reason
//! keeps its own row, marked `collapsed_into` that row and left out of
//! history, so its slot stays leased.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::StoreError;

/// The table, created on every open of the identity store, with no schema
/// version bump (see `work_claims::SCHEMA`).
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_job_runs (
        id               TEXT PRIMARY KEY,
        job_id           TEXT NOT NULL,
        job_source       TEXT NOT NULL,
        job_name         TEXT NOT NULL DEFAULT '',
        template_id      TEXT NOT NULL DEFAULT '',
        template_version TEXT NOT NULL DEFAULT '',
        trigger_kind     TEXT NOT NULL,
        scheduled_for_ms INTEGER,
        triggered_by     TEXT NOT NULL DEFAULT '',
        attempt          INTEGER NOT NULL DEFAULT 1,
        state            TEXT NOT NULL,
        reason           TEXT NOT NULL DEFAULT '',
        infra            TEXT NOT NULL DEFAULT '',
        outcome          TEXT NOT NULL DEFAULT 'unknown',
        summary          TEXT NOT NULL DEFAULT '',
        target_agent_uid TEXT NOT NULL DEFAULT '',
        block_id         TEXT NOT NULL DEFAULT '',
        turn_id          INTEGER,
        account_id       TEXT NOT NULL DEFAULT '',
        provider         TEXT NOT NULL DEFAULT '',
        started_at_ms    INTEGER NOT NULL,
        ended_at_ms      INTEGER,
        cost_usd         REAL NOT NULL DEFAULT 0,
        cost_known       INTEGER NOT NULL DEFAULT 0,
        cost_partial     INTEGER NOT NULL DEFAULT 0,
        output_tokens    INTEGER NOT NULL DEFAULT 0,
        steps            INTEGER NOT NULL DEFAULT 0,
        links            TEXT NOT NULL DEFAULT '{}',
        skip_count       INTEGER NOT NULL DEFAULT 0,
        last_skip_at_ms  INTEGER,
        reporter         TEXT NOT NULL DEFAULT '',
        recorded_by      TEXT NOT NULL DEFAULT '',
        collapsed_into   TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_ids_job_runs_job_started ON db_job_runs(job_id, started_at_ms);
    CREATE UNIQUE INDEX IF NOT EXISTS idx_ids_job_runs_slot ON db_job_runs(job_id, scheduled_for_ms)
        WHERE scheduled_for_ms IS NOT NULL;
    CREATE INDEX IF NOT EXISTS idx_ids_job_runs_state ON db_job_runs(state);
    CREATE INDEX IF NOT EXISTS idx_ids_job_runs_account_started ON db_job_runs(account_id, started_at_ms);
    CREATE TABLE IF NOT EXISTS db_job_flags (
        key        TEXT PRIMARY KEY,
        value      TEXT NOT NULL DEFAULT '',
        set_at_ms  INTEGER NOT NULL,
        set_by     TEXT NOT NULL DEFAULT ''
    );";

/// Columns added to `db_job_runs` after its first shape, run on every open
/// (`apply_schema`) as `cron::JOB_TABLES` is: a table an earlier
/// build created gains them, and a new column with a default needs no
/// schema version bump.
const JOB_RUNS_COLUMNS: [&str; 1] = ["ALTER TABLE db_job_runs ADD COLUMN collapsed_into TEXT NOT NULL DEFAULT ''"];

/// Create the tables (the ledger's, and its incidents', `job_incidents`),
/// then add any column the ledger lacks; "duplicate column" is the column
/// already being there.
pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    conn.execute_batch(super::job_incidents::SCHEMA)?;
    conn.execute_batch(super::job_cloud::SCHEMA)?;
    conn.execute_batch(super::job_events::SCHEMA)?;
    super::migrations::apply_additive_columns(conn, super::job_events::COLUMNS)?;
    super::migrations::apply_additive_columns(conn, JOB_RUNS_COLUMNS)
}

pub(super) const COLS: &str = "id, job_id, job_source, job_name, template_id, template_version, trigger_kind, \
     scheduled_for_ms, triggered_by, attempt, state, reason, infra, outcome, summary, target_agent_uid, \
     block_id, turn_id, account_id, provider, started_at_ms, ended_at_ms, cost_usd, cost_known, \
     cost_partial, output_tokens, steps, links, skip_count, last_skip_at_ms, reporter, recorded_by";

/// Run states (§3.1).
pub mod state {
    pub const SCHEDULED: &str = "scheduled";
    pub const SKIPPED: &str = "skipped";
    /// Catch-up `latest`'s one coalesced fire, waiting for its agent.
    pub const PENDING: &str = "pending";
    pub const RUNNING: &str = "running";
    pub const FINISHED: &str = "finished";
    pub const MISSED: &str = "missed";
    /// A cloud run that reported start and then nothing within its time limit (§4.4).
    pub const LOST: &str = "lost";
    /// The states a run can still move on from, while `ended_at_ms` is
    /// unset: `OPEN_NOT_ENDED`'s list, and [`super::JobRun::is_open`].
    pub const OPEN: [&str; 3] = [SCHEDULED, PENDING, RUNNING];
}

/// Why a run was skipped, missed or stopped, or how a pending one ended
/// (§3.1; the ones P1 writes).
pub mod reason {
    pub const APP_NOT_RUNNING: &str = "app_not_running";
    /// The computer slept through the slot, with AgentMux running.
    pub const COMPUTER_ASLEEP: &str = "computer_asleep";
    /// A cloud job's expected slot and its grace passed with no event for it (§4.4).
    pub const NO_REPORT: &str = "no_report";
    /// A local job's slot passed while AgentMux was running and nothing started it: the job's
    /// scheduler task is gone or stalled, and no row was written for the slot (§4.4).
    pub const NOT_STARTED: &str = "not_started";
    /// A cloud run's `finished` event came after the watchdog gave it up.
    pub const LATE: &str = "late";
    pub const TARGET_MISSING: &str = "target_missing";
    pub const TARGET_STOPPED: &str = "target_stopped";
    /// The run's message is held for its agent, which can't take it now; the run stays `pending` until it lands or is
    /// dropped (`jobs::held`).
    pub const HELD: &str = "held";
    /// A person stopped the turn the run's kept message was in.
    pub const STOPPED: &str = "stopped";
    /// The drone whose message the run keeps was deleted, is no longer one message, or has a new owner.
    pub const DRONE_CHANGED: &str = "drone_changed";
    /// The message went to the computer its agent is on, which holds it; how it ends there isn't heard here. The run
    /// ends as a `pending` one does, with this reason: no failure, and no recovery of a failing job.
    pub const PASSED_ON: &str = "passed_on";
    /// A newer pending fire replaced this one.
    pub const SUPERSEDED: &str = "superseded";
    /// The job's next fire time passed before its agent came back.
    pub const EXPIRED: &str = "expired";
    /// The job was paused when its slot came.
    pub const PAUSED: &str = "paused";
    /// Every job was paused by the operator (Pause all) when its slot came.
    pub const PAUSED_ALL: &str = "paused_all";
    /// The job's previous run was still running (policy `overlap`): a skipped
    /// slot, or the one buffered run waiting for it.
    pub const OVERLAP: &str = "overlap";
    /// A run of the job's concurrency group is running; this one waits.
    pub const GROUP_BUSY: &str = "group_busy";
    /// Three unattended agent runs are running already; this one waits.
    pub const GLOBAL_LIMIT: &str = "global_limit";
    /// An infrastructure failure's retry, waiting out its backoff.
    pub const RETRY_WAIT: &str = "retry_wait";
    /// An event's run, waiting out the trigger's `delay` (`links.due_at_ms` is when it may start).
    pub const DELAY_WAIT: &str = "delay_wait";
    /// The job had already started as many runs as its maximum allows.
    pub const MAX_FIRES: &str = "max_fires";
    /// The run was stopped at the job's `timeout_minutes`.
    pub const TIMEOUT: &str = "timeout";
    /// The job's spend today, with the run's own cap, would pass its daily
    /// cap (§5.3): the slot is skipped.
    pub const JOB_CAP: &str = "job_cap";
    /// The same for the account the run would use.
    pub const ACCOUNT_CAP: &str = "account_cap";
    /// An event job already started its `max_per_hour` runs in the last hour: the event is skipped.
    pub const RATE: &str = "rate";
    /// A `message` job reached its messages a day to another agent.
    pub const MESSAGE_CAP: &str = "message_cap";
    /// The run was stopped at its per-run cap.
    pub const RUN_CAP: &str = "run_cap";
    /// The skips a cap makes: the once-a-day alert and "over cap today".
    pub const CAPS: [&str; 4] = [JOB_CAP, ACCOUNT_CAP, MESSAGE_CAP, RATE];
    /// The reasons a `scheduled` run waits to start with.
    pub const WAITING: [&str; 5] = [OVERLAP, GROUP_BUSY, GLOBAL_LIMIT, RETRY_WAIT, DELAY_WAIT];
}

/// Infrastructure status (§3.1; the ones P1 writes).
pub mod infra {
    pub const OK: &str = "ok";
    pub const ERROR: &str = "error";
    pub const TIMEOUT: &str = "timeout";
    pub const INTERRUPTED: &str = "interrupted";
    /// The run reached its per-run cap and was stopped (§5.3).
    pub const OVER_BUDGET: &str = "over_budget";
}

/// What a run concluded, separate from whether it ran (§2).
pub const OUTCOMES: &[&str] = &["ok", "findings", "failed", "unknown"];

/// The longest `summary` kept (§3.1).
pub const SUMMARY_MAX_CHARS: usize = 300;

/// `text` cut to [`SUMMARY_MAX_CHARS`], on a character boundary.
pub fn clip_summary(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= SUMMARY_MAX_CHARS {
        return text.to_string();
    }
    let mut s: String = text.chars().take(SUMMARY_MAX_CHARS - 1).collect();
    s.push('…');
    s
}

/// One row of `db_job_runs`. Field meanings are the spec's table (§3.1).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JobRun {
    pub id: String,
    pub job_id: String,
    pub job_source: String,
    pub job_name: String,
    #[serde(default)]
    pub template_id: String,
    #[serde(default)]
    pub template_version: String,
    pub trigger: String,
    #[ts(type = "number | null")]
    pub scheduled_for_ms: Option<i64>,
    pub triggered_by: String,
    #[ts(type = "number")]
    pub attempt: i64,
    pub state: String,
    pub reason: String,
    pub infra: String,
    pub outcome: String,
    pub summary: String,
    pub target_agent_uid: String,
    pub block_id: String,
    #[ts(type = "number | null")]
    pub turn_id: Option<i64>,
    pub account_id: String,
    pub provider: String,
    #[ts(type = "number")]
    pub started_at_ms: i64,
    #[ts(type = "number | null")]
    pub ended_at_ms: Option<i64>,
    pub cost_usd: f64,
    pub cost_known: bool,
    pub cost_partial: bool,
    #[ts(type = "number")]
    pub output_tokens: i64,
    #[ts(type = "number")]
    pub steps: i64,
    /// JSON object: the transcript, a Drone run, reported links.
    #[ts(type = "Record<string, unknown>")]
    pub links: serde_json::Value,
    #[ts(type = "number")]
    pub skip_count: i64,
    #[ts(type = "number | null")]
    pub last_skip_at_ms: Option<i64>,
    #[serde(default)]
    pub reporter: String,
    pub recorded_by: String,
}

impl JobRun {
    /// A new row for `job_id` in `state`, started now, with every other field
    /// empty.
    pub fn new(id: &str, job_id: &str, job_source: &str, job_name: &str, trigger: &str, state: &str, now_ms: i64) -> Self {
        JobRun {
            id: id.to_string(),
            job_id: job_id.to_string(),
            job_source: job_source.to_string(),
            job_name: job_name.to_string(),
            trigger: trigger.to_string(),
            attempt: 1,
            state: state.to_string(),
            outcome: "unknown".to_string(),
            started_at_ms: now_ms,
            links: serde_json::json!({}),
            ..Default::default()
        }
    }

    /// Whether the run can still move on: what `OPEN_NOT_ENDED` selects.
    pub fn is_open(&self) -> bool {
        self.ended_at_ms.is_none() && state::OPEN.contains(&self.state.as_str())
    }
}

pub(super) fn row_to_run(row: &Row) -> rusqlite::Result<JobRun> {
    let links: String = row.get("links")?;
    Ok(JobRun {
        id: row.get("id")?,
        job_id: row.get("job_id")?,
        job_source: row.get("job_source")?,
        job_name: row.get("job_name")?,
        template_id: row.get("template_id")?,
        template_version: row.get("template_version")?,
        trigger: row.get("trigger_kind")?,
        scheduled_for_ms: row.get("scheduled_for_ms")?,
        triggered_by: row.get("triggered_by")?,
        attempt: row.get("attempt")?,
        state: row.get("state")?,
        reason: row.get("reason")?,
        infra: row.get("infra")?,
        outcome: row.get("outcome")?,
        summary: row.get("summary")?,
        target_agent_uid: row.get("target_agent_uid")?,
        block_id: row.get("block_id")?,
        turn_id: row.get("turn_id")?,
        account_id: row.get("account_id")?,
        provider: row.get("provider")?,
        started_at_ms: row.get("started_at_ms")?,
        ended_at_ms: row.get("ended_at_ms")?,
        cost_usd: row.get("cost_usd")?,
        cost_known: row.get::<_, i64>("cost_known")? != 0,
        cost_partial: row.get::<_, i64>("cost_partial")? != 0,
        output_tokens: row.get("output_tokens")?,
        steps: row.get("steps")?,
        links: serde_json::from_str(&links).unwrap_or_else(|_| serde_json::json!({})),
        skip_count: row.get("skip_count")?,
        last_skip_at_ms: row.get("last_skip_at_ms")?,
        reporter: row.get("reporter")?,
        recorded_by: row.get("recorded_by")?,
    })
}

/// A finished turn's figures, from the turn ledger (§3.2).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RunCost {
    pub cost_usd: f64,
    pub cost_known: bool,
    pub output_tokens: i64,
    pub steps: i64,
}

/// States a run can still move on from. A pending run that was superseded
/// or expired keeps its state, with `ended_at_ms` set: it is closed. The
/// list is [`state::OPEN`] (a test holds them equal).
const OPEN_NOT_ENDED: &str = "state IN ('scheduled','pending','running') AND ended_at_ms IS NULL";

/// A decisive run: one that finished, or failed (a miss, a lost run, an
/// expired pending fire, a failing infrastructure status or outcome). The
/// same rule as `jobs::verdict::decisive`, whose test checks the two agree.
const DECISIVE: &str = "((state IN ('finished','missed','lost')
                             OR (state = 'pending' AND reason = 'expired')
                             OR infra IN ('error','timeout','over_budget','interrupted')
                             OR outcome = 'failed')
                            AND NOT (json_valid(links) AND json_extract(links, '$.retried_by') IS NOT NULL)
                            AND NOT (((infra = 'interrupted' AND reason IN ('stopped','overlap'))
                                      OR (state = 'missed' AND reason = 'stopped' AND json_valid(links) AND json_extract(links, '$.by_person') IS NOT NULL))
                                     AND outcome NOT IN ('ok','findings','failed')))";

/// Insert one run row, ignoring a duplicate id or slot. Returns the number of rows inserted (0 or 1).
pub(super) fn insert_run_row(conn: &rusqlite::Connection, run: &JobRun) -> Result<usize, StoreError> {
    Ok(conn.execute(
        &format!(
            "INSERT OR IGNORE INTO db_job_runs ({COLS}) VALUES \
             (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32)"
        ),
        params![
            run.id,
            run.job_id,
            run.job_source,
            run.job_name,
            run.template_id,
            run.template_version,
            run.trigger,
            run.scheduled_for_ms,
            run.triggered_by,
            run.attempt,
            run.state,
            run.reason,
            run.infra,
            run.outcome,
            run.summary,
            run.target_agent_uid,
            run.block_id,
            run.turn_id,
            run.account_id,
            run.provider,
            run.started_at_ms,
            run.ended_at_ms,
            run.cost_usd,
            run.cost_known as i64,
            run.cost_partial as i64,
            run.output_tokens,
            run.steps,
            run.links.to_string(),
            run.skip_count,
            run.last_skip_at_ms,
            run.reporter,
            run.recorded_by,
        ],
    )?)
}

impl Store {
    /// Create the table if this store doesn't have it yet (a test store, or
    /// one opened before this build). Idempotent.
    pub fn job_runs_ensure_schema(&self) -> Result<(), StoreError> {
        apply_schema(&self.conn().lock().unwrap())
    }

    /// Insert `run`. `Ok(false)` when its slot (`job_id`, `scheduled_for_ms`)
    /// or its id is already taken: another scheduler has this slot.
    pub fn job_run_insert(&self, run: &JobRun) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(insert_run_row(&conn, run)? > 0)
    }

    pub fn job_run_get(&self, id: &str) -> Result<Option<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn
            .query_row(&format!("SELECT {COLS} FROM db_job_runs WHERE id = ?1"), params![id], row_to_run)
            .optional()?)
    }

    /// The row of Drone run `drone_run_id` when it has ended: `None` while one is open, or when there is none.
    pub fn job_run_ended_for_drone(&self, drone_run_id: &str) -> Result<Option<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let newest = conn
            .query_row(
                &format!(
                    "SELECT {COLS} FROM db_job_runs WHERE json_extract(links, '$.drone_run_id') = ?1
                      ORDER BY ended_at_ms IS NULL DESC, ended_at_ms DESC LIMIT 1"
                ),
                params![drone_run_id],
                row_to_run,
            )
            .optional()?;
        Ok(newest.filter(|run| run.ended_at_ms.is_some()))
    }

    /// A job's runs, newest first, at most `limit`, started before `before`
    /// when given (for paging).
    pub fn job_runs_for_job(&self, job_id: &str, limit: i64, before: Option<i64>) -> Result<Vec<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_job_runs
              WHERE job_id = ?1 AND collapsed_into = '' AND (?2 IS NULL OR started_at_ms < ?2)
              ORDER BY started_at_ms DESC, rowid DESC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(params![job_id, before, limit.max(0)], row_to_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The newest runs across every job/source (the Runs history), newest first, at most `limit`, before `before`
    /// (ms epoch, exclusive) when given. `job_ids`: only runs of these ids (trigger ids, drone ids or aliases), when
    /// Some; an empty list returns no runs.
    pub fn job_runs_recent(&self, limit: i64, before: Option<i64>, job_ids: Option<&[String]>) -> Result<Vec<JobRun>, StoreError> {
        use rusqlite::types::Value;
        let conn = self.conn().lock().unwrap();
        let mut sql = format!(
            "SELECT {COLS} FROM db_job_runs WHERE collapsed_into = '' AND (?1 IS NULL OR started_at_ms < ?1)"
        );
        let mut values: Vec<Value> = vec![
            before.map(Value::Integer).unwrap_or(Value::Null),
            Value::Integer(limit.max(0)),
        ];
        if let Some(ids) = job_ids {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let marks = (0..ids.len()).map(|i| format!("?{}", i + 3)).collect::<Vec<_>>().join(",");
            sql.push_str(&format!(" AND job_id IN ({marks})"));
            values.extend(ids.iter().map(|id| Value::Text(id.clone())));
        }
        sql.push_str(" ORDER BY started_at_ms DESC, rowid DESC LIMIT ?2");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), row_to_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The newest run of `job_id` that finished and did its work (outcome `ok` or `findings`), however many newer runs
    /// did not: a listing cut to the newest few can miss it.
    pub fn job_run_last_good(&self, job_id: &str) -> Result<Option<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_job_runs
              WHERE job_id = ?1 AND collapsed_into = '' AND state = 'finished' AND outcome IN ('ok', 'findings')
              ORDER BY COALESCE(ended_at_ms, started_at_ms) DESC, rowid DESC LIMIT 1"
        ))?;
        let mut rows = stmt.query_map(params![job_id], row_to_run)?;
        Ok(rows.next().transpose()?)
    }

    /// The newest run of every job the ledger has runs of, whatever its source (scheduled, Drone or cloud),
    /// newest first, at most `limit`.
    pub fn job_runs_latest_per_job(&self, limit: i64) -> Result<Vec<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_job_runs r
              WHERE collapsed_into = ''
                AND r.rowid = (SELECT rowid FROM db_job_runs
                                WHERE job_id = r.job_id AND collapsed_into = ''
                                ORDER BY started_at_ms DESC, rowid DESC LIMIT 1)
              ORDER BY started_at_ms DESC, rowid DESC LIMIT ?1"
        ))?;
        let rows = stmt.query_map(params![limit.max(0)], row_to_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The ids of the jobs the ledger has runs of that `text` names: by id, or by the name its runs carry.
    pub fn job_ids_named(&self, text: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT DISTINCT job_id FROM db_job_runs WHERE job_id = ?1 OR job_name = ?1 ORDER BY job_id")?;
        let rows = stmt.query_map(params![text], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Whether the ledger has a row for the job's `slot_ms`, whatever its state: a run, a skip or a miss. Every
    /// way a scheduled slot is handled writes one (the slot's unique index, §3.1), so a slot without a row was
    /// never handled.
    pub fn job_run_slot_taken(&self, job_id: &str, slot_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_job_runs WHERE job_id = ?1 AND scheduled_for_ms = ?2",
            params![job_id, slot_ms],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// The job's newest run, if any.
    pub fn job_run_last(&self, job_id: &str) -> Result<Option<JobRun>, StoreError> {
        Ok(self.job_runs_for_job(job_id, 1, None)?.pop())
    }

    /// The job's newest decisive run: one that finished, or failed (a miss,
    /// a lost run, an expired pending fire, a failing infrastructure status
    /// or outcome). Skips, and runs still scheduled, pending or running, are
    /// passed over however many there are. The same rule as
    /// `jobs::verdict::decisive`, whose test checks the two agree.
    pub fn job_run_last_decisive(&self, job_id: &str) -> Result<Option<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn
            .query_row(
                &format!(
                    "SELECT {COLS} FROM db_job_runs
                      WHERE job_id = ?1 AND collapsed_into = '' AND {DECISIVE}
                      ORDER BY started_at_ms DESC, rowid DESC LIMIT 1"
                ),
                params![job_id],
                row_to_run,
            )
            .optional()?)
    }

    /// The job's decisive runs that have ended, in the order they ended
    /// (`ended_at_ms`, then `id`): the ones after `after` (an ended time and
    /// a run id), at most `limit`; with no `after`, only the newest. What
    /// the incident keeper walks (`jobs::incidents`).
    pub fn job_runs_decisive_after(
        &self,
        job_id: &str,
        after: Option<(i64, &str)>,
        limit: i64,
    ) -> Result<Vec<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let base = format!(
            "SELECT {COLS} FROM db_job_runs
              WHERE job_id = ?1 AND collapsed_into = '' AND ended_at_ms IS NOT NULL AND {DECISIVE}"
        );
        let rows = match after {
            Some((ended, id)) => {
                let mut stmt = conn.prepare(&format!(
                    "{base} AND (ended_at_ms > ?2 OR (ended_at_ms = ?2 AND id > ?3)) ORDER BY ended_at_ms, id LIMIT ?4"
                ))?;
                let rows = stmt.query_map(params![job_id, ended, id, limit.max(0)], row_to_run)?;
                rows.collect::<Result<Vec<_>, _>>()?
            }
            None => {
                let mut stmt = conn.prepare(&format!("{base} ORDER BY ended_at_ms DESC, id DESC LIMIT 1"))?;
                let rows = stmt.query_map(params![job_id], row_to_run)?;
                rows.collect::<Result<Vec<_>, _>>()?
            }
        };
        Ok(rows)
    }

    /// Turn the just-inserted placeholder `id` into a skip for `reason`, or,
    /// when the job's previous row is a skip for the same reason, fold it
    /// into that row (`skip_count` + `count`), so consecutive skips show as
    /// one row (§3.1). A folded placeholder stays, marked `collapsed_into`
    /// and hidden from history, so the unique index keeps its slot taken: a
    /// second scheduler accounting for the same slot finds it leased and
    /// doesn't count it again. Returns the id of the row that shows the skip.
    pub fn job_run_skip(&self, id: &str, reason: &str, count: i64, now_ms: i64) -> Result<String, StoreError> {
        self.skip_row_if(id, reason, count, now_ms, "1")
    }

    /// [`Self::job_run_skip`] for a run that another AgentMux may have taken since it was read: only one still waiting
    /// is skipped. An admitted one is `scheduled` too, with no reason, until its delivery ends.
    pub fn job_run_skip_waiting(&self, id: &str, reason: &str, now_ms: i64) -> Result<String, StoreError> {
        self.skip_row_if(id, reason, 1, now_ms, "state = 'scheduled' AND ended_at_ms IS NULL AND reason <> ''")
    }

    /// The skip, when the row meets `only`: checked and written under one write lock.
    fn skip_row_if(&self, id: &str, reason: &str, count: i64, now_ms: i64, only: &str) -> Result<String, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let job_id: Option<String> = tx
            .query_row(&format!("SELECT job_id FROM db_job_runs WHERE id = ?1 AND {only}"), params![id], |r| r.get(0))
            .optional()?;
        let Some(job_id) = job_id else {
            return Ok(id.to_string());
        };
        let previous: Option<(String, String, String)> = tx
            .query_row(
                "SELECT id, state, reason FROM db_job_runs
                  WHERE job_id = ?1 AND id <> ?2 AND collapsed_into = ''
                  ORDER BY started_at_ms DESC, rowid DESC LIMIT 1",
                params![job_id, id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let held_by = match previous {
            Some((prev, st, why)) if st == state::SKIPPED && why == reason => {
                tx.execute(
                    "UPDATE db_job_runs SET skip_count = skip_count + ?2, last_skip_at_ms = ?3 WHERE id = ?1",
                    params![prev, count, now_ms],
                )?;
                tx.execute(
                    "UPDATE db_job_runs SET state = ?2, reason = ?3, collapsed_into = ?4, ended_at_ms = ?5 WHERE id = ?1",
                    params![id, state::SKIPPED, reason, prev, now_ms],
                )?;
                prev
            }
            _ => {
                tx.execute(
                    "UPDATE db_job_runs SET state = ?2, reason = ?3, skip_count = ?4, last_skip_at_ms = ?5,
                            ended_at_ms = ?5
                      WHERE id = ?1",
                    params![id, state::SKIPPED, reason, count, now_ms],
                )?;
                id.to_string()
            }
        };
        tx.commit()?;
        Ok(held_by)
    }

    /// A delivered run is being worked on: who has it, from when.
    pub fn job_run_mark_running(
        &self,
        id: &str,
        target_agent_uid: &str,
        block_id: &str,
        account_id: &str,
        provider: &str,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            &format!(
                "UPDATE db_job_runs
                    SET state = ?2, reason = CASE WHEN json_valid(links) AND json_extract(links, '$.by_person') IS NOT NULL THEN 'stopped' ELSE '' END, block_id = ?3,
                        account_id = CASE WHEN ?4 <> '' THEN ?4 ELSE account_id END, provider = ?5,
                        target_agent_uid = CASE WHEN ?6 <> '' THEN ?6 ELSE target_agent_uid END,
                        links = CASE WHEN state = 'pending' AND json_valid(links)
                                THEN json_set(links, '$.waited_since_ms', COALESCE(json_extract(links, '$.waited_since_ms'), started_at_ms))
                                ELSE links END,
                        started_at_ms = ?7, ended_at_ms = NULL
                  WHERE id = ?1 AND {OPEN_NOT_ENDED}"
            ),
            params![id, state::RUNNING, block_id, account_id, provider, target_agent_uid, now_ms],
        )?;
        Ok(n > 0)
    }

    /// An open run's message is with its agent and kept: running from `since_ms`, said in one write with the link that
    /// says so. `false` for a run that is over.
    pub fn job_run_set_kept(&self, id: &str, since_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        const LINKS: &str = "CASE WHEN json_valid(links) THEN links ELSE '{}' END";
        let n = conn.execute(
            &format!(
                "UPDATE db_job_runs
                    SET state = 'running', reason = '', started_at_ms = ?2,
                        links = json_set({LINKS}, '$.kept', json_object('since_ms', ?2),
                                '$.waited_since_ms', COALESCE(json_extract({LINKS}, '$.waited_since_ms'), started_at_ms))
                  WHERE id = ?1 AND {OPEN_NOT_ENDED}"
            ),
            params![id, since_ms],
        )?;
        Ok(n > 0)
    }

    /// Record the pane and agent that received a run's message, without changing its state or arming a turn follow: a
    /// one-step Message drone delivers once and ends, but the agent that took it can still report the run.
    pub fn job_run_set_receiver(&self, id: &str, target_agent_uid: &str, block_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            "UPDATE db_job_runs
                SET block_id = CASE WHEN ?2 <> '' THEN ?2 ELSE block_id END,
                    target_agent_uid = CASE WHEN ?3 <> '' THEN ?3 ELSE target_agent_uid END
              WHERE id = ?1",
            params![id, block_id, target_agent_uid],
        )?;
        Ok(n > 0)
    }

    /// `job_id` was paused: mark its runs that are being delivered (admitted, no answer yet; not a Run now), so one that
    /// reaches nobody doesn't wait to be sent later, and none is retried.
    pub fn job_runs_call_off(&self, job_id: &str) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_job_runs
                SET links = json_set(CASE WHEN json_valid(links) THEN links ELSE '{}' END, '$.called_off', json('true'))
              WHERE job_id = ?1 AND ended_at_ms IS NULL AND trigger_kind <> 'manual'
                AND ((state = 'scheduled' AND reason = '')
                  OR (state = 'running' AND json_valid(links) AND json_extract(links, '$.kept') IS NOT NULL
                      AND json_extract(links, '$.sent_from_hold') IS NULL))",
            params![job_id],
        )?)
    }

    /// A fire that reached no one: `missed` (closed) or, under catch-up
    /// `latest`, `pending` (waiting for its agent), with `why`. One called off
    /// meanwhile ([`Self::job_runs_call_off`]) waits for nobody: it ends as `paused`.
    pub fn job_run_set_undelivered(&self, id: &str, new_state: &str, why: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        const CALLED_OFF: &str = "(?2 = 'pending' AND json_valid(links) AND json_extract(links, '$.called_off') = 1)";
        let n = conn.execute(
            &format!(
                "UPDATE db_job_runs
                    SET state = ?2, reason = CASE WHEN {CALLED_OFF} THEN ?5 ELSE ?3 END,
                        ended_at_ms = CASE WHEN ?2 <> 'pending' OR {CALLED_OFF} THEN ?4 ELSE NULL END
                  WHERE id = ?1 AND {OPEN_NOT_ENDED}"
            ),
            params![id, new_state, why, now_ms, reason::PAUSED],
        )?;
        Ok(n > 0)
    }

    /// End a job's waiting pending fires (other than `except`) with `why`
    /// (`superseded`, `expired`, `paused`). Returns their ids. A run whose message is held is one of them only for a
    /// pause, which takes the message back (never a Run now's); otherwise that message still goes, and its run ends with it.
    pub fn job_runs_end_pending(&self, job_id: &str, except: &str, why: &str, now_ms: i64) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "UPDATE db_job_runs SET reason = ?3, ended_at_ms = ?4
              WHERE job_id = ?1 AND id <> ?2 AND state = 'pending' AND (reason <> ?5 OR (?3 = ?6 AND trigger_kind <> 'manual')) AND ended_at_ms IS NULL
              RETURNING id",
        )?;
        let rows = stmt.query_map(params![job_id, except, why, now_ms, reason::HELD, reason::PAUSED], |r| r.get(0))?;
        Ok(rows.collect::<Result<Vec<String>, _>>()?)
    }

    /// Whether a run of `job_id` waits with its message held for the agent.
    pub fn job_run_held_waiting(&self, job_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT 1 FROM db_job_runs WHERE job_id = ?1 AND state = 'pending' AND reason = ?2 AND ended_at_ms IS NULL")?;
        Ok(stmt.exists(params![job_id, reason::HELD])?)
    }

    /// End one waiting pending fire with `why`.
    pub fn job_run_end_one_pending(&self, id: &str, why: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            "UPDATE db_job_runs SET reason = ?2, ended_at_ms = ?3
              WHERE id = ?1 AND state = 'pending' AND ended_at_ms IS NULL",
            params![id, why, now_ms],
        )?;
        Ok(n > 0)
    }

    /// The cron runs that take a place: running, or admitted and being
    /// delivered (`scheduled` with no waiting reason). Overlap, concurrency
    /// groups and the global limit count these.
    pub fn job_runs_occupying(&self) -> Result<Vec<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_job_runs
              WHERE job_source = 'cron' AND ended_at_ms IS NULL
                AND (state = 'running' OR (state = 'scheduled' AND reason = ''))
              ORDER BY started_at_ms"
        ))?;
        let rows = stmt.query_map([], row_to_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The cron runs waiting to start, oldest first: `scheduled` with a
    /// waiting reason ([`reason::WAITING`]).
    pub fn job_runs_waiting(&self) -> Result<Vec<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let list = reason::WAITING.iter().map(|r| format!("'{r}'")).collect::<Vec<_>>().join(",");
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_job_runs
              WHERE job_source = 'cron' AND state = 'scheduled' AND ended_at_ms IS NULL AND reason IN ({list})
              ORDER BY started_at_ms, rowid"
        ))?;
        let rows = stmt.query_map([], row_to_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Make the just-inserted `scheduled` run wait for `why`.
    pub fn job_run_set_wait(&self, id: &str, why: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            "UPDATE db_job_runs SET reason = ?2 WHERE id = ?1 AND state = 'scheduled' AND ended_at_ms IS NULL",
            params![id, why],
        )?;
        Ok(n > 0)
    }

    /// A waiting run starts: its reason is cleared if it still is `from`
    /// (only one scheduler admits it), and its start is now.
    pub fn job_run_admit(&self, id: &str, from: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            "UPDATE db_job_runs SET reason = '', started_at_ms = ?3
              WHERE id = ?1 AND state = 'scheduled' AND reason = ?2 AND ended_at_ms IS NULL",
            params![id, from, now_ms],
        )?;
        Ok(n > 0)
    }

    /// A person stopped the agent in `block_id`, which holds the messages of the `held` runs: each of those, and each
    /// running on the pane, says a person stopped it. A run still waiting keeps its reason until it ends.
    pub fn job_runs_note_stopped(&self, block_id: &str, held: &[String]) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        let mark = |which: &str, key: &str| {
            conn.execute(
                &format!(
                    "UPDATE db_job_runs
                        SET links = json_set(CASE WHEN json_valid(links) THEN links ELSE '{{}}' END, '$.by_person', json('true')),
                            reason = CASE WHEN state = 'running' THEN ?2 ELSE reason END
                      WHERE {which} = ?1 AND ?1 <> '' AND state IN ('pending','running') AND ended_at_ms IS NULL"
                ),
                params![key, reason::STOPPED],
            )
        };
        mark("block_id", block_id)?;
        for id in held {
            mark("id", id)?;
        }
        Ok(())
    }

    /// Close a still-open run that something stopped (the timeout, a
    /// `cancel_other` overlap): `finished` with `infra`, `why` as its reason
    /// and `summary`. `false` when it was already closed.
    pub fn job_run_stop(&self, id: &str, infra_status: &str, why: &str, summary: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            &format!(
                "UPDATE db_job_runs
                    SET state = 'finished', infra = ?2, reason = ?3, summary = ?4, ended_at_ms = ?5
                  WHERE id = ?1 AND {OPEN_NOT_ENDED}"
            ),
            params![id, infra_status, why, clip_summary(summary), now_ms],
        )?;
        Ok(n > 0)
    }

    /// Close an open run that did its work at once (a filed task): `finished`,
    /// infra `ok`, with the outcome it concluded.
    pub fn job_run_conclude(&self, id: &str, outcome: &str, summary: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            &format!(
                "UPDATE db_job_runs
                    SET state = 'finished', infra = 'ok', outcome = ?2, summary = ?3, ended_at_ms = ?4
                  WHERE id = ?1 AND {OPEN_NOT_ENDED}"
            ),
            params![id, outcome, clip_summary(summary), now_ms],
        )?;
        Ok(n > 0)
    }

    /// The turn a running run started or joined; `partial` when it joined a
    /// turn already running, so its cost includes other work.
    pub fn job_run_bind_turn(&self, id: &str, turn_id: i64, partial: bool) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            "UPDATE db_job_runs SET turn_id = ?2, cost_partial = ?3 WHERE id = ?1 AND state = 'running'",
            params![id, turn_id, partial as i64],
        )?;
        Ok(n > 0)
    }

    /// Close a still-open run as `finished` with `infra`, its cost, and a
    /// summary when the run has none yet. `false` when it was already closed.
    pub fn job_run_finish(
        &self,
        id: &str,
        infra_status: &str,
        cost: Option<RunCost>,
        summary: &str,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let c = cost.unwrap_or_default();
        let n = conn.execute(
            &format!(
                "UPDATE db_job_runs
                    SET state = ?10, infra = ?2, ended_at_ms = ?3,
                        cost_usd = CASE WHEN ?4 THEN ?5 ELSE cost_usd END,
                        cost_known = CASE WHEN ?4 THEN ?6 ELSE cost_known END,
                        output_tokens = CASE WHEN ?4 THEN ?7 ELSE output_tokens END,
                        steps = CASE WHEN ?4 THEN ?8 ELSE steps END,
                        summary = CASE WHEN summary = '' THEN ?9 ELSE summary END
                  WHERE id = ?1 AND {OPEN_NOT_ENDED}"
            ),
            params![
                id,
                infra_status,
                now_ms,
                cost.is_some(),
                c.cost_usd,
                c.cost_known as i64,
                c.output_tokens,
                c.steps,
                clip_summary(summary),
                state::FINISHED
            ],
        )?;
        Ok(n > 0)
    }

    /// The run's own verdict (§3.2): its outcome, a summary, links merged
    /// into `links.reported`. Refused for a run that never ran. A report
    /// that changes the outcome of a run that has ended moves the incident
    /// keeper's cursor back to just before it, in the same transaction, so
    /// the run is judged again (`job_incidents`).
    pub fn job_run_report(
        &self,
        id: &str,
        outcome: &str,
        summary: &str,
        links: &serde_json::Value,
    ) -> Result<bool, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let current: Option<(String, String, String, Option<i64>)> = tx
            .query_row(
                "SELECT links, outcome, job_id, ended_at_ms FROM db_job_runs WHERE id = ?1 AND state IN ('running','finished')",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((current, was, job_id, ended)) = current else {
            return Ok(false);
        };
        let mut merged: serde_json::Value = serde_json::from_str(&current).unwrap_or_else(|_| serde_json::json!({}));
        if !merged.is_object() {
            merged = serde_json::json!({});
        }
        if !links.is_null() {
            merged["reported"] = links.clone();
        }
        tx.execute(
            "UPDATE db_job_runs SET outcome = ?2, summary = ?3, links = ?4 WHERE id = ?1",
            params![id, outcome, clip_summary(summary), merged.to_string()],
        )?;
        if let (true, Some(ended)) = (was != outcome, ended) {
            tx.execute(
                "UPDATE db_job_incident_cursors SET ended_at_ms = ?2, run_id = ''
                  WHERE job_id = ?1 AND (ended_at_ms > ?2 OR (ended_at_ms = ?2 AND run_id >= ?3))",
                params![job_id, ended, id],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Merge `extra`'s keys into the run's `links`.
    pub fn job_run_add_links(&self, id: &str, extra: &serde_json::Value) -> Result<(), StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let current: Option<String> =
            tx.query_row("SELECT links FROM db_job_runs WHERE id = ?1", params![id], |r| r.get(0)).optional()?;
        let Some(current) = current else {
            return Ok(());
        };
        let mut merged: serde_json::Value = serde_json::from_str(&current).unwrap_or_else(|_| serde_json::json!({}));
        if let (Some(m), Some(e)) = (merged.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                m.insert(k.clone(), v.clone());
            }
        }
        tx.execute("UPDATE db_job_runs SET links = ?2 WHERE id = ?1", params![id, merged.to_string()])?;
        tx.commit()?;
        Ok(())
    }

    /// The harness refused the turn of a run still open: `line` heads its summary, ahead of anything the agent reported,
    /// and `links.refused` keeps `why`, where no report writes.
    pub fn job_run_note_refused(&self, id: &str, why: &str, line: &str) -> Result<(), StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let current: Option<(String, String)> = tx
            .query_row(&format!("SELECT links, summary FROM db_job_runs WHERE id = ?1 AND {OPEN_NOT_ENDED}"), params![id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((links, summary)) = current else {
            return Ok(());
        };
        let mut links: serde_json::Value = serde_json::from_str(&links).unwrap_or_else(|_| serde_json::json!({}));
        if !links.is_object() {
            links = serde_json::json!({});
        }
        links["refused"] = why.into();
        let summary = if summary.is_empty() { line.to_string() } else { format!("{line}. Reported first: {summary}") };
        tx.execute("UPDATE db_job_runs SET links = ?2, summary = ?3 WHERE id = ?1", params![id, links.to_string(), clip_summary(&summary)])?;
        tx.commit()?;
        Ok(())
    }

    /// Every open run of `job_source` this channel wrote (`recorded_by`
    /// `<channel>@…`), in `states`.
    pub fn job_runs_open_recorded_by(
        &self,
        channel: &str,
        job_source: &str,
        states: &[&str],
    ) -> Result<Vec<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let list = states.iter().map(|s| format!("'{}'", s.replace('\'', ""))).collect::<Vec<_>>().join(",");
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_job_runs
              WHERE job_source = ?1 AND state IN ({list})
                AND (recorded_by = ?2 OR substr(recorded_by, 1, length(?2) + 1) = ?2 || '@')
              ORDER BY started_at_ms"
        ))?;
        let rows = stmt.query_map(params![job_source, channel], row_to_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Every open run `channel` follows for the channel that fired it
    /// (`links.followed_by_channel`, #1988).
    pub fn job_runs_open_followed_by(&self, channel: &str) -> Result<Vec<JobRun>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_job_runs
              WHERE {OPEN_NOT_ENDED}
                AND CASE WHEN json_valid(links) THEN json_extract(links, '$.followed_by_channel') END = ?1
              ORDER BY started_at_ms"
        ))?;
        let rows = stmt.query_map(params![channel], row_to_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Record `skip`, a `skipped` row for one slot (`scheduled_for_ms` set,
    /// `skip_count` 1). When the job's newest row is a skip for the same
    /// reason, the slot is counted into that row (`skip_count` + 1,
    /// `last_skip_at_ms`) and `skip` is kept hidden under it
    /// (`collapsed_into`), so consecutive skips show as one row while every
    /// slot keeps its own row in the unique `(job_id, scheduled_for_ms)`
    /// index: the slot stays leased, and another scheduler sharing the job
    /// can't fire it later (after Resume all, say). A slot already taken (by
    /// another instance's count, or a fire) counts nothing.
    pub fn job_run_record_skip_slot(&self, skip: &JobRun) -> Result<(), StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let newest: Option<(String, String, String)> = tx
            .query_row(
                "SELECT id, state, reason FROM db_job_runs
                  WHERE job_id = ?1 AND collapsed_into = ''
                  ORDER BY started_at_ms DESC, rowid DESC LIMIT 1",
                params![skip.job_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let fold_into = newest.filter(|(_, st, why)| st == state::SKIPPED && *why == skip.reason).map(|(id, _, _)| id);
        let inserted = tx.execute(
            &format!(
                "INSERT OR IGNORE INTO db_job_runs ({COLS}, collapsed_into) VALUES \
                 (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33)"
            ),
            params![
                skip.id,
                skip.job_id,
                skip.job_source,
                skip.job_name,
                skip.template_id,
                skip.template_version,
                skip.trigger,
                skip.scheduled_for_ms,
                skip.triggered_by,
                skip.attempt,
                skip.state,
                skip.reason,
                skip.infra,
                skip.outcome,
                skip.summary,
                skip.target_agent_uid,
                skip.block_id,
                skip.turn_id,
                skip.account_id,
                skip.provider,
                skip.started_at_ms,
                skip.ended_at_ms,
                skip.cost_usd,
                skip.cost_known as i64,
                skip.cost_partial as i64,
                skip.output_tokens,
                skip.steps,
                skip.links.to_string(),
                if fold_into.is_some() { 0 } else { skip.skip_count },
                skip.last_skip_at_ms,
                skip.reporter,
                skip.recorded_by,
                fold_into.as_deref().unwrap_or(""),
            ],
        )?;
        if inserted > 0 {
            if let Some(into) = &fold_into {
                tx.execute(
                    "UPDATE db_job_runs SET skip_count = skip_count + 1,
                            last_skip_at_ms = MAX(COALESCE(last_skip_at_ms, 0), ?2)
                      WHERE id = ?1",
                    params![into, skip.scheduled_for_ms],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The job's spend since `since_ms`: the summed `cost_usd` of its runs
    /// started then or later, and whether any of them reported a cost.
    pub fn job_runs_cost_since(&self, job_id: &str, since_ms: i64) -> Result<(f64, bool), StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.query_row(
            "SELECT COALESCE(SUM(cost_usd), 0), COALESCE(MAX(cost_known), 0) FROM db_job_runs
              WHERE job_id = ?1 AND collapsed_into = '' AND started_at_ms >= ?2",
            params![job_id, since_ms],
            |r| Ok((r.get::<_, f64>(0)?, r.get::<_, i64>(1)? != 0)),
        )?)
    }

    /// A switch every job honours (`db_job_flags`), if it is set.
    pub fn job_flag_get(&self, key: &str) -> Result<Option<JobFlag>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT value, set_at_ms, set_by FROM db_job_flags WHERE key = ?1",
                params![key],
                |r| Ok(JobFlag { value: r.get(0)?, set_at_ms: r.get(1)?, set_by: r.get(2)? }),
            )
            .optional()?)
    }

    /// Set the switch `key`, by `set_by`, now. Setting it again keeps the
    /// first time it was set.
    pub fn job_flag_set(&self, key: &str, value: &str, set_by: &str, now_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_job_flags (key, value, set_at_ms, set_by) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value, now_ms, set_by],
        )?;
        Ok(())
    }

    /// Clear the switch `key`. `false` when it wasn't set.
    pub fn job_flag_clear(&self, key: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("DELETE FROM db_job_flags WHERE key = ?1", params![key])? > 0)
    }
}

/// A switch in `db_job_flags`: its value, when it was set and by whom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JobFlag {
    pub value: String,
    #[ts(type = "number")]
    pub set_at_ms: i64,
    pub set_by: String,
}

#[cfg(test)]
#[path = "job_runs_tests.rs"]
mod tests;
