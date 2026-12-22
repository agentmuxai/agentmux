// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A factory stage's hold flag and work-in-progress limit (`db_factory_stage_ops`).
//!
//! Claims and `Tasks start` do not share one statement. [`hold_exclusion_sql`] is the one predicate each of
//! them AND-s in, so a held stage is skipped without a check after the claim (that would burn an attempt).
//! The predicate covers the states those statements can take: a waiting task is Spec'd or Backlog, a failed
//! one is Needs you, a handed-in one is Review. A claimed row is not one of their targets.

use rusqlite::{params, OptionalExtension};

use super::store::Store;
use super::StoreError;

/// One stage's operate row. An empty [`StageOp::held_reason`] means the stage is not held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageOp {
    pub board: String,
    pub stage: String,
    pub held_reason: String,
    pub wip: Option<i64>,
    pub age_limit_s: Option<i64>,
    pub enforce: bool,
    pub seat: String,
    pub by: String,
    pub at: i64,
}

/// `queue` is the `db_work_queue` alias already in the statement (`q`).
pub fn hold_exclusion_sql(queue: &str) -> String {
    let queue = alias(queue);
    format!(
        "NOT EXISTS (
            SELECT 1 FROM db_work_cards hc
            JOIN db_factory_stage_ops hop
              ON hop.board = hc.board_id AND hop.held_reason <> ''
             AND hop.stage = {stage}
           WHERE hc.work_id = {queue}.id)",
        stage = stage_id_sql(queue),
        queue = queue,
    )
}

fn alias(queue: &str) -> &str {
    if queue.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !queue.is_empty() {
        queue
    } else {
        "q"
    }
}

/// The stage id a waiting task sits in: the board stage whose `takes` includes its source, else the source.
fn stage_id_sql(queue: &str) -> String {
    format!(
        "(SELECT COALESCE(
            (SELECT json_extract(j.value, '$.id')
               FROM db_boards b,
                    json_each(CASE WHEN json_valid(b.stages) THEN json_extract(b.stages, '$.stages') ELSE '[]' END) j
              WHERE b.id = hc.board_id
                AND EXISTS (
                      SELECT 1 FROM json_each(json_extract(j.value, '$.takes')) tk
                       WHERE tk.value = src.source)
              LIMIT 1),
            src.source)
           FROM (SELECT {source} AS source) src)",
        source = source_sql(queue),
    )
}

fn source_sql(queue: &str) -> String {
    format!(
        "CASE WHEN {queue}.state IN ('open', 'held') AND {specd} THEN 'specd' \
              WHEN {queue}.state IN ('open', 'held') THEN 'backlog' \
              WHEN {queue}.state IN ('blocked', 'failed') THEN 'needs' \
              WHEN {queue}.state = 'review' THEN 'review' \
              ELSE 'backlog' END",
        queue = queue,
        specd = specd_sql(queue),
    )
}

/// The board's Spec'd test, as SQL: a done spec or research predecessor, and no unfinished one.
fn specd_sql(queue: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM db_work_deps d JOIN db_work_queue pred ON pred.id = d.after_id \
                    WHERE d.work_id = {queue}.id AND lower(trim(pred.kind)) IN ('spec', 'research') AND pred.state = 'done') \
          AND NOT EXISTS (SELECT 1 FROM db_work_deps d JOIN db_work_queue pred ON pred.id = d.after_id \
                    WHERE d.work_id = {queue}.id AND pred.state NOT IN ('done', 'cancelled')))",
        queue = queue,
    )
}

fn row_to_op(r: &rusqlite::Row) -> rusqlite::Result<StageOp> {
    let enforce: i64 = r.get("enforce")?;
    Ok(StageOp {
        board: r.get("board")?,
        stage: r.get("stage")?,
        held_reason: r.get("held_reason")?,
        wip: r.get("wip")?,
        age_limit_s: r.get("age_limit_s")?,
        enforce: enforce != 0,
        seat: r.get("seat")?,
        by: r.get("by_agent")?,
        at: r.get("at")?,
    })
}

impl Store {
    /// The hold on the stage a task currently sits in, as `(stage, reason)`: the stage is derived by the same
    /// SQL as [`hold_exclusion_sql`], so a refusal names the hold that actually kept a claim from taking it.
    pub fn work_hold_of(&self, work_id: &str) -> Result<Option<(String, String)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = format!(
            "SELECT hop.stage, hop.held_reason
               FROM db_work_queue q
               JOIN db_work_cards hc ON hc.work_id = q.id
               JOIN db_factory_stage_ops hop
                 ON hop.board = hc.board_id AND hop.held_reason <> ''
                AND hop.stage = {stage}
              WHERE q.id = ?1
              LIMIT 1",
            stage = stage_id_sql("q"),
        );
        Ok(conn.query_row(&sql, params![work_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    pub fn factory_stage_get(&self, board: &str, stage: &str) -> Result<Option<StageOp>, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT board, stage, held_reason, wip, age_limit_s, enforce, seat, by_agent, at
                   FROM db_factory_stage_ops WHERE board = ?1 AND stage = ?2",
                params![board, stage],
                row_to_op,
            )
            .optional()?)
    }

    /// Set the hold flag. A later `wip` or seat write leaves the reason in place.
    pub fn factory_stage_hold(&self, board: &str, stage: &str, reason: &str, by: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_factory_stage_ops (board, stage, held_reason, by_agent, at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (board, stage) DO UPDATE SET held_reason = excluded.held_reason, by_agent = excluded.by_agent, at = excluded.at",
            params![board, stage, reason, by, now],
        )?;
        Ok(())
    }

    /// Clear the hold flag. The limit and the seat stay.
    pub fn factory_stage_release(&self, board: &str, stage: &str, by: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_factory_stage_ops SET held_reason = '', by_agent = ?3, at = ?4 WHERE board = ?1 AND stage = ?2",
            params![board, stage, by, now],
        )?;
        Ok(())
    }

    /// Set the limit. `None` clears it. Does not change the seat or the hold flag.
    pub fn factory_stage_wip(
        &self,
        board: &str,
        stage: &str,
        wip: Option<i64>,
        age_limit_s: Option<i64>,
        enforce: bool,
        by: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        let enforce = i64::from(enforce);
        conn.execute(
            "INSERT INTO db_factory_stage_ops (board, stage, wip, age_limit_s, enforce, by_agent, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (board, stage) DO UPDATE SET
               wip = excluded.wip, age_limit_s = excluded.age_limit_s, enforce = excluded.enforce,
               by_agent = excluded.by_agent, at = excluded.at",
            params![board, stage, wip, age_limit_s, enforce, by, now],
        )?;
        Ok(())
    }

    /// The seat `assign_next` matches. A limit or a hold does not clear it.
    pub fn factory_stage_put_seat(&self, board: &str, stage: &str, seat: &str, by: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO db_factory_stage_ops (board, stage, seat, by_agent, at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (board, stage) DO UPDATE SET seat = excluded.seat, by_agent = excluded.by_agent, at = excluded.at",
            params![board, stage, seat, by, now],
        )?;
        Ok(())
    }
}
