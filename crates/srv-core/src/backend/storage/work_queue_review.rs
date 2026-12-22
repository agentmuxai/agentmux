// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A holder that stops with a pull request of its task still open did not abandon the task: when its lease runs out
//! (`work_queue_reap`), the task goes to Review with its holder, where the merge of that pull request closes it
//! (`kanban::prs::close_merged`), and no claim hands it to another agent as new work.

use rusqlite::{params, Connection};

use super::work_queue::work_state;
use super::StoreError;

/// Moves every claimed task whose lease ran out by `now_ms` and that has a linked pull request still open (and none merged)
/// to Review. The holder is kept; the lease is not needed there (`claim_expires` NULL), as for a task handed in.
/// Returns how many moved.
pub(super) fn expired_with_open_pr_to_review(conn: &Connection, now_ms: i64) -> Result<usize, StoreError> {
    let moved = conn.execute(
        &format!(
            "UPDATE db_work_queue
                SET state = '{review}', claim_expires = NULL,
                    expired_holder = claimed_by, expired_holder_uid = claimed_by_uid, updated_at = ?1
              WHERE state = '{c}' AND claim_expires IS NOT NULL AND claim_expires <= ?1
                AND EXISTS (SELECT 1 FROM db_work_card_prs p
                             WHERE p.work_id = db_work_queue.id AND p.unlinked = 0 AND p.state = 'open' AND p.merged_at IS NULL)
                AND NOT EXISTS (SELECT 1 FROM db_work_card_prs p
                                 WHERE p.work_id = db_work_queue.id AND p.unlinked = 0 AND p.merged_at IS NOT NULL)",
            review = work_state::REVIEW,
            c = work_state::CLAIMED
        ),
        params![now_ms],
    )?;
    Ok(moved)
}
