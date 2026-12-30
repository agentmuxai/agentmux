// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Kanban reads that answer with numbers and not cards (`work_board.rs` holds the cards): how many tasks the full
//! list holds, and the few columns the Needs-you count reads.

use rusqlite::params;

use super::store::Store;
use super::work_board::ensure_card;
use super::work_boards::number_unboarded;
use super::work_queue::work_state;
use super::StoreError;

/// The few queue columns a Needs-you count reads and the task's board: enough to count what needs the operator without
/// reading or attaching any card fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardNeedRow {
    pub id: String,
    pub state: String,
    pub claimed_by: String,
    pub claimed_by_uid: String,
    pub board_id: String,
}

/// How many rows the full list holds (same window, board and limit as `work_board_list_in`), read on an existing
/// connection so a delta's count and changed rows come from one snapshot.
pub(super) fn count_window(conn: &rusqlite::Connection, board_id: Option<&str>, finished_since_ms: i64, limit: usize) -> Result<i64, StoreError> {
    let sql = format!(
        "SELECT (SELECT COUNT(*) FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
                  WHERE q.state NOT IN ('{done}', '{cancelled}', '{failed}') AND (?3 = '' OR c.board_id = ?3))
              + (SELECT COUNT(*) FROM (
                  SELECT 1 FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
                   WHERE q.state IN ('{done}', '{cancelled}', '{failed}') AND q.updated_at >= ?1
                     AND (?3 = '' OR c.board_id = ?3)
                   LIMIT ?2))",
        done = work_state::DONE,
        cancelled = work_state::CANCELLED,
        failed = work_state::FAILED,
    );
    let n: i64 = conn.query_row(&sql, params![finished_since_ms, limit as i64, board_id.unwrap_or("")], |r| r.get(0))?;
    Ok(n)
}

impl Store {
    /// How many tasks the full list shows (the same rows and limit as `work_board_list_in`), for a delta's client to
    /// notice a purged/deleted task and resync the board.
    pub fn work_board_count_in(&self, board_id: Option<&str>, finished_since_ms: i64, limit: usize) -> Result<i64, StoreError> {
        let conn = self.conn().lock().unwrap();
        count_window(&conn, board_id, finished_since_ms, limit)
    }

    /// The rows the list shows, reduced to what the Needs-you count reads: same window, order and limit as
    /// `work_board_list_in`, with no card fields or attachments.
    pub fn work_board_need_rows(&self, finished_since_ms: i64, limit: usize, now_ms: i64) -> Result<Vec<BoardNeedRow>, StoreError> {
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
            "SELECT q.state, q.claimed_by, q.claimed_by_uid, c.board_id, q.id
               FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE q.state NOT IN ('{done}', '{cancelled}', '{failed}') OR q.id IN (
                    SELECT f.id FROM db_work_queue f
                     WHERE f.state IN ('{done}', '{cancelled}', '{failed}') AND f.updated_at >= ?1
                       AND f.id IN (SELECT work_id FROM db_work_cards)
                     ORDER BY f.updated_at DESC LIMIT ?2)
              ORDER BY q.updated_at DESC",
            done = work_state::DONE,
            cancelled = work_state::CANCELLED,
            failed = work_state::FAILED,
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![finished_since_ms, limit as i64], |r| {
            Ok(BoardNeedRow {
                state: r.get(0)?,
                claimed_by: r.get(1)?,
                claimed_by_uid: r.get(2)?,
                board_id: r.get(3)?,
                id: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}
