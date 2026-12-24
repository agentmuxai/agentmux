// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The three updates that finish a task: handed in to Review, completed to done, accepted to done. A factory's gates are
//! judged before them, and each has a form that changes nothing once the card's evidence moved past what was judged
//! (`work_factory_evidence.rs`): the comparison and the change are one statement.

use rusqlite::params;

use super::store::Store;
use super::work_board::Moved;
use super::work_factory_evidence::unmoved_sql;
use super::work_queue::{work_state, HolderMatch};
use super::work_queue_holder::holder_or_expired_update;
use super::StoreError;

impl Store {
    /// Mark a claimed item finished. Same holder + fence guard as heartbeat — a stale completion from a previous claim
    /// must not close out a newer one with an old result.
    pub fn work_queue_complete(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        result: &str,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        self.work_queue_complete_unmoved(id, agent_id, caller_uid, attempt, result, now_ms, None)
    }

    /// [`work_queue_complete`](Self::work_queue_complete), only while the card's evidence is at revision `seen`.
    #[allow(clippy::too_many_arguments)]
    pub fn work_queue_complete_unmoved(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        result: &str,
        now_ms: i64,
        seen: Option<i64>,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let unmoved = unmoved_sql(seen);
        let conn = self.conn().lock().unwrap();
        holder_or_expired_update(
            &conn,
            |holder, expired| {
                format!(
                    "UPDATE db_work_queue
                        SET state = '{done}', result = ?4, claim_expires = NULL,
                            expired_holder = '', expired_holder_uid = '', updated_at = ?5
                      WHERE id = ?1 AND attempts = ?3
                        AND (({holder} AND state = '{c}')
                             OR ({expired} AND state IN ('{open}', '{held}', '{failed}', '{review}'))){unmoved}",
                    done = work_state::DONE,
                    c = work_state::CLAIMED,
                    open = work_state::OPEN,
                    held = work_state::HELD,
                    failed = work_state::FAILED,
                    review = work_state::REVIEW,
                )
            },
            params![id, agent_id, attempt, result, now_ms, caller_uid],
        )
    }

    /// The holder hands the task in: `claimed` (or `blocked`) to `review`, keeping the holder for a send-back. Fenced.
    pub fn work_submit(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        result: &str,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        self.work_submit_unmoved(id, agent_id, caller_uid, attempt, result, now_ms, None)
    }

    /// [`work_submit`](Self::work_submit), only while the card's evidence is at revision `seen`.
    #[allow(clippy::too_many_arguments)]
    pub fn work_submit_unmoved(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        result: &str,
        now_ms: i64,
        seen: Option<i64>,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let unmoved = unmoved_sql(seen);
        let conn = self.conn().lock().unwrap();
        holder_or_expired_update(
            &conn,
            |holder, expired| {
                format!(
                    "UPDATE db_work_queue
                        SET state = '{r}', result = ?4, claim_expires = NULL,
                            claimed_by = CASE WHEN claimed_by = '' THEN ?2 ELSE claimed_by END,
                            claimed_by_uid = CASE WHEN claimed_by_uid = '' THEN ?6 ELSE claimed_by_uid END,
                            expired_holder = '', expired_holder_uid = '', updated_at = ?5
                      WHERE id = ?1 AND attempts = ?3
                        AND (({holder} AND state IN ('{c}', '{b}'))
                             OR ({expired} AND state IN ('{open}', '{held}', '{failed}', '{review}'))){unmoved}",
                    r = work_state::REVIEW,
                    c = work_state::CLAIMED,
                    b = work_state::BLOCKED,
                    open = work_state::OPEN,
                    held = work_state::HELD,
                    failed = work_state::FAILED,
                    review = work_state::REVIEW,
                )
            },
            params![id, agent_id, attempt, result, now_ms, caller_uid],
        )
    }

    /// A handed-in task is accepted: Review to done.
    pub fn work_accept(&self, work_id: &str, now_ms: i64) -> Result<Option<Moved>, StoreError> {
        self.work_accept_unmoved(work_id, now_ms, None)
    }

    /// [`work_accept`](Self::work_accept), only while the card's evidence is at revision `seen`.
    pub fn work_accept_unmoved(&self, work_id: &str, now_ms: i64, seen: Option<i64>) -> Result<Option<Moved>, StoreError> {
        let sql = format!(
            "UPDATE db_work_queue SET state = '{done}', updated_at = ?2, expired_holder = '', expired_holder_uid = '',
                    claim_expires = NULL
              WHERE id = ?1 AND state = '{review}'{unmoved}",
            done = work_state::DONE,
            review = work_state::REVIEW,
            unmoved = unmoved_sql(seen),
        );
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(&sql, params![work_id, now_ms])?;
        Ok((n > 0).then(|| Moved { from: work_state::REVIEW.to_string(), to: work_state::DONE.to_string() }))
    }
}
