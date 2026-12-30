// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A holder that stops with a pull request of its task still open did not abandon the task: when its lease runs out
//! (`work_queue_reap`), the task goes to Review with its holder, where the merge of that pull request closes it
//! (`kanban::prs::close_merged`), and no claim hands it to another agent as new work. Nor is a task whose pull request
//! has merged: it is held for a person, who knows whether anything is left.

use rusqlite::{params, Connection};

use super::store::Store;
use super::work_queue::{work_state, CLAIMED_BY_NAME, LEASE_EXPIRED_MERGED, LEASE_EXPIRED_STARTED};
use super::StoreError;

/// A merge nobody has answered since, by sending the task back, reopening it, lifting its hold or starting it while
/// held (a claim by the task's name is not such a decision). The merge is read from the task's record
/// (`db_work_prs`) as well as the pull request's row, which may still say open when the merge was just seen.
fn unanswered_merge() -> String {
    format!(
        "EXISTS (SELECT 1 FROM (SELECT work_id, merged_at FROM db_work_card_prs WHERE unlinked = 0
                               UNION ALL SELECT work_id, merged_at FROM db_work_prs) p
                  WHERE p.work_id = db_work_queue.id
                    AND p.merged_at > COALESCE((SELECT MAX(e.at) FROM db_work_events e
                                                 WHERE e.work_id = db_work_queue.id
                                                   AND (e.kind IN ('reopened', 'sent_back')
                                                        OR (e.kind = 'unheld' AND e.body <> '{CLAIMED_BY_NAME}')
                                                        OR (e.kind = 'started' AND e.from_state = '{held}'))), 0))",
        held = work_state::HELD
    )
}

/// Moves every claimed task whose lease ran out by `now_ms` and that has a linked pull request still open (and none merged)
/// to Review. The holder is kept; the lease is not needed there (`claim_expires` NULL), as for a task handed in.
/// Returns how many moved. With `only`, no other task is looked at.
pub(super) fn expired_with_open_pr_to_review(conn: &Connection, now_ms: i64, only: Option<&str>) -> Result<usize, StoreError> {
    let moved = conn.execute(
        &format!(
            "UPDATE db_work_queue
                SET state = '{review}', claim_expires = NULL,
                    expired_holder = claimed_by, expired_holder_uid = claimed_by_uid, updated_at = ?1
              WHERE state = '{c}' AND claim_expires IS NOT NULL AND claim_expires <= ?1
                AND (?2 IS NULL OR id = ?2)
                AND EXISTS (SELECT 1 FROM db_work_card_prs p
                             WHERE p.work_id = db_work_queue.id AND p.unlinked = 0 AND p.state = 'open' AND p.merged_at IS NULL)
                AND NOT EXISTS (SELECT 1 FROM db_work_card_prs p
                                 WHERE p.work_id = db_work_queue.id AND p.unlinked = 0 AND p.merged_at IS NOT NULL)
                AND NOT {unanswered}",
            unanswered = unanswered_merge(),
            review = work_state::REVIEW,
            c = work_state::CLAIMED
        ),
        params![now_ms, only],
    )?;
    Ok(moved)
}

/// A task whose holder was not running, but that has work on it, is not handed out again or failed: held, with the reason
/// on the card (`why`, else that the lease ran out). A merged pull request holds it whatever claims are left, until
/// somebody answers that merge (`unanswered_merge`); a link or progress on the card holds it once the claims ran out. One
/// attempt is added, never taken back (the attempt number fences a claim's own calls), so lifting the hold lets someone
/// claim it again.
pub(super) fn expired_with_work_to_held(conn: &Connection, now_ms: i64, only: Option<&str>, why: Option<&str>) -> Result<usize, StoreError> {
    let merged = "EXISTS (SELECT 1 FROM db_work_card_prs p
                           WHERE p.work_id = db_work_queue.id AND p.merged_at IS NOT NULL AND p.unlinked = 0)
                  OR EXISTS (SELECT 1 FROM db_work_prs p WHERE p.work_id = db_work_queue.id AND p.merged_at IS NOT NULL)";
    // A merge may never be recorded (a pull request linked after it merged), so the link alone counts too.
    let started = "EXISTS (SELECT 1 FROM db_work_card_prs p WHERE p.work_id = db_work_queue.id AND p.unlinked = 0)
                   OR EXISTS (SELECT 1 FROM db_work_cards c
                               WHERE c.work_id = db_work_queue.id AND (c.note <> '' OR c.checklist NOT IN ('', '[]')))";
    let last = "attempts >= max_attempts";
    let merged = format!("{unanswered} OR ({last} AND ({merged}))", unanswered = unanswered_merge());
    let started = format!("{last} AND ({started})");
    let mut moved = 0;
    for (due, expired) in [(merged, LEASE_EXPIRED_MERGED), (started, LEASE_EXPIRED_STARTED)] {
        moved += conn.execute(
            &format!(
                "UPDATE db_work_queue
                    SET state = '{held}', claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                        expired_holder = claimed_by, expired_holder_uid = claimed_by_uid,
                        result = CASE WHEN result = '' THEN COALESCE(?3, '{expired}') ELSE result END,
                        max_attempts = MAX(max_attempts, attempts + 1),
                        updated_at = ?1
                  WHERE state = '{c}' AND claim_expires IS NOT NULL
                    AND claim_expires <= ?1 AND (?2 IS NULL OR id = ?2)
                    AND ({due})",
                held = work_state::HELD,
                c = work_state::CLAIMED
            ),
            params![now_ms, only, why],
        )?;
    }
    Ok(moved)
}

impl Store {
    /// Gives up the claim of a holder that was quit or stopped, by the rules a run-out lease follows: a task with an open
    /// pull request goes to Review with its holder; one with a merged pull request nobody has answered is held, as is
    /// one with work on it and no claims left; any other is released as usual. `false` when this holder no longer has it.
    pub fn work_queue_stopped(&self, id: &str, holder: &str, holder_uid: &str, attempt: i64, reason: &str, now_ms: i64) -> Result<bool, StoreError> {
        {
            let conn = self.conn().lock().unwrap();
            // Only this claim's lease runs out, and only this task is moved.
            let n = conn.execute(
                &format!("UPDATE db_work_queue SET claim_expires = ?4 WHERE id = ?1 AND claimed_by = ?2 AND attempts = ?3 AND state = '{}'", work_state::CLAIMED),
                params![id, holder, attempt, now_ms],
            )?;
            if n == 0 {
                return Ok(false);
            }
            if expired_with_open_pr_to_review(&conn, now_ms, Some(id))? + expired_with_work_to_held(&conn, now_ms, Some(id), Some(reason))? > 0 {
                return Ok(true);
            }
        }
        Ok(self.work_queue_release(id, holder, holder_uid, attempt, reason, now_ms)?.is_some())
    }
}
