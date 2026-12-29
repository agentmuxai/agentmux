// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Reading the board's tasks: the whole list, one board's, and the tasks a query matches.

use rusqlite::params;

use super::{ensure_card, q_cols, row_to_card, BoardTask, CARD_COLS};
use crate::backend::storage::store::Store;
use crate::backend::storage::work_boards::{attach_boards, number_unboarded};
use crate::backend::storage::work_deps::attach_after;
use crate::backend::storage::work_queue::{row_to_item, work_state};
use crate::backend::storage::StoreError;

/// Which tasks [`Store::work_board_match`] keeps; an empty field or `None` matches any.
#[derive(Debug, Clone, Copy, Default)]
pub struct TaskMatch<'a> {
    pub state: &'a str,
    pub claimed_by: &'a str,
    pub pr_url: &'a str,
    /// Only the tasks last changed at or before this; the answer then has the longest-unchanged first, so a limit keeps those.
    pub updated_at_most: Option<i64>,
    /// With `updated_at_most`: only what follows this task, as (its `updated_at`, its id), in that answer's order.
    pub after: Option<(i64, &'a str)>,
}

impl Store {
    /// The tasks the board shows: every one not finished, and the finished
    /// ones (done, cancelled, failed) that changed since `finished_since_ms`.
    /// Gives every task a card first, so older builds' tasks get numbers.
    pub fn work_board_list(&self, finished_since_ms: i64, limit: usize, now_ms: i64) -> Result<Vec<BoardTask>, StoreError> {
        self.work_board_list_in(None, finished_since_ms, limit, now_ms)
    }

    /// [`Self::work_board_list`] for one board (by id), or every board when `None`.
    pub fn work_board_list_in(
        &self,
        board_id: Option<&str>,
        finished_since_ms: i64,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<BoardTask>, StoreError> {
        self.work_board_read(board_id, &TaskMatch::default(), finished_since_ms, limit, now_ms)
    }

    /// The tasks of [`Self::work_board_list`] that `wanted` keeps, on every board, newest first (longest-unchanged first
    /// with `updated_at_most`). The limit is applied to the matches, so an old task is found however many newer ones there are.
    pub fn work_board_match(
        &self,
        wanted: &TaskMatch<'_>,
        finished_since_ms: i64,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<BoardTask>, StoreError> {
        self.work_board_read(None, wanted, finished_since_ms, limit, now_ms)
    }

    fn work_board_read(
        &self,
        board_id: Option<&str>,
        wanted: &TaskMatch<'_>,
        finished_since_ms: i64,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<BoardTask>, StoreError> {
        let conn = self.conn().lock().unwrap();
        number_unboarded(&conn)?;
        let mut stmt =
            conn.prepare("SELECT id FROM db_work_queue WHERE id NOT IN (SELECT work_id FROM db_work_cards) ORDER BY created_at")?;
        let missing = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for id in &missing {
            ensure_card(&conn, id, now_ms)?;
        }
        let sql = format!(
            "SELECT {q}, {CARD_COLS} FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE (q.state NOT IN ('{done}', '{cancelled}', '{failed}') OR q.updated_at >= ?1)
                AND (?3 = '' OR c.board_id = ?3)
                AND (?4 = '' OR q.state = ?4)
                AND (?5 = '' OR q.claimed_by = ?5)
                AND (?6 = '' OR c.pr_url = ?6)
                AND q.updated_at <= ?7
                AND (?8 IS NULL OR q.updated_at > ?8 OR (q.updated_at = ?8 AND q.id > ?9))
              ORDER BY {order}
              LIMIT ?2",
            q = q_cols(),
            order = if wanted.updated_at_most.is_some() { "q.updated_at ASC, q.id ASC" } else { "q.updated_at DESC" },
            done = work_state::DONE,
            cancelled = work_state::CANCELLED,
            failed = work_state::FAILED,
        );
        let mut stmt = conn.prepare(&sql)?;
        let updated_at_most = wanted.updated_at_most.unwrap_or(i64::MAX);
        let rows = stmt.query_map(
            params![
                finished_since_ms,
                limit as i64,
                board_id.unwrap_or(""),
                wanted.state,
                wanted.claimed_by,
                wanted.pr_url,
                updated_at_most,
                wanted.after.map(|(at, _)| at),
                wanted.after.map_or("", |(_, id)| id)
            ],
            |r| Ok(BoardTask { item: row_to_item(r)?, card: row_to_card(r)? }),
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        attach_boards(&conn, &mut out)?;
        attach_after(&conn, &mut out)?;
        crate::backend::storage::work_prs::attach_prs(&conn, &mut out)?;
        crate::backend::storage::work_card_prs::attach_card_prs(&conn, &mut out)?;
        crate::backend::storage::work_done::attach_done(&conn, &mut out)?;
        crate::backend::storage::work_media::attach_media(&conn, &mut out)?;
        crate::backend::storage::work_spend::attach_tokens(&conn, &mut out)?;
        Ok(out)
    }
}
