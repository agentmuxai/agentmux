// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a message that names a task hands it to an agent or unblocks it, which is more than naming it
//! (`backend::message_digest`: a status about the agent's own work in hand may wait).

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

impl Store {
    /// Whether one of the tasks numbered `nums` is for `agent` and not taken yet (open and aimed at it), or is its own
    /// and stopped (on hold or blocked), by UID, else by name.
    pub fn work_numbers_handed_or_stopped(&self, nums: &[i64], agent_uid: &str, agent_slug: &str) -> Result<bool, StoreError> {
        if nums.is_empty() {
            return Ok(false);
        }
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT 1 FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id
              WHERE c.board_num = ?1 AND c.board_id = (SELECT id FROM db_boards WHERE is_default = 1 LIMIT 1)
                AND ((q.state = 'open' AND q.claimed_by_uid = '' AND q.claimed_by = ''
                       AND (q.target_agent_uid = ?2 OR (q.target_agent_uid = '' AND ?3 != '' AND q.target_agent = ?3)))
                  OR (q.state IN ('held', 'blocked')
                       AND (q.target_agent_uid = ?2 OR q.claimed_by_uid = ?2
                            OR (q.target_agent_uid = '' AND ?3 != '' AND q.target_agent = ?3)
                            OR (q.claimed_by_uid = '' AND ?3 != '' AND q.claimed_by = ?3))))
              LIMIT 1",
        )?;
        for n in nums {
            if stmt.exists(params![n, agent_uid, agent_slug])? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
