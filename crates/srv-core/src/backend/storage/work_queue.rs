// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Muxqueue — the universal agent work queue.
//!
//! One row = one unit of work that ANY agent may claim, as opposed to jekt,
//! which is addressed push delivery to a named recipient right now. See
//! `docs/reports/REPORT_UNIVERSAL_AGENT_WORK_QUEUE_2026_09_01.md` for why this
//! is a new primitive rather than a feature of the Drone or Swarm panes.
//!
//! Shaped deliberately as `db_cron_jobs`' sibling: cron is this row with a
//! TIME trigger, this is the same row with a READINESS trigger. `not_before`
//! makes that relationship literal.
//!
//! **This lives in the always-global identity store, never the per-channel
//! one** (`db_work_queue` in `run_identity_store_schema`). A per-channel queue
//! would mean "any agent IN THIS CHANNEL can pick it up", which is close to
//! useless when every local/dev/portable build is its own channel.
//!
//! ## Claiming is a lease, not a lock
//!
//! A claim carries `claim_expires`. A claimant that dies without completing
//! loses the row back to the pool when [`Store::work_queue_reap`] runs. This is
//! deliberate, and copies `db_background_tasks`' `last_seen_ms` heartbeat
//! pattern rather than a bare `claimed` boolean — a bare flag reproduces the
//! stuck-`running`-forever incident class (agentmux issue #2518), where a row
//! whose owner vanished is indistinguishable from one being actively worked.
//!
//! `attempts`/`max_attempts` bound that recycling, so a poison item that
//! crashes every taker is eventually parked in `failed` instead of cycling
//! forever.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::StoreError;

/// The note on a task whose last lease expired after a pull request of it merged: held, not failed.
pub const LEASE_EXPIRED_MERGED: &str =
    "lease expired after every claim was used, but a pull request of this task merged: check what is left, then complete it or take it back";

/// The same, for a task with a linked pull request or its holder's progress and no merge recorded.
pub const LEASE_EXPIRED_STARTED: &str =
    "lease expired after every claim was used, but this task has a pull request or progress on it: check what is left, then complete it or take it back";

/// Lifecycle state of a queue item. Stored as TEXT.
pub mod work_state {
    /// Claimable.
    pub const OPEN: &str = "open";
    /// Held under an unexpired lease by `claimed_by`.
    pub const CLAIMED: &str = "claimed";
    /// Finished successfully.
    pub const DONE: &str = "done";
    /// Gave up — either an explicit failure or `max_attempts` exhausted.
    pub const FAILED: &str = "failed";
    /// Withdrawn by a human/agent before completion.
    pub const CANCELLED: &str = "cancelled";
    /// Waiting, not to be started until the operator says so (Kanban,
    /// SPEC_WARDEN_KANBAN_2026_10_20.md §6.2). Never claimable.
    pub const HELD: &str = "held";
    /// Its holder asked the operator something (`Tasks` `ask`); the holder
    /// keeps it and the lease is paused (`claim_expires` NULL).
    pub const BLOCKED: &str = "blocked";
    /// Handed in (`Tasks` `submit`), waiting for the operator to accept it or
    /// send it back. The holder is kept, so a send-back returns it to them.
    pub const REVIEW: &str = "review";
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkItem {
    pub id: String,
    pub title: String,
    /// The instruction injected into whichever agent claims this.
    pub payload: String,
    /// Free-form tag for filtering (`"review"`, `"repro"`, …). Empty = untyped.
    #[serde(default)]
    pub kind: String,
    /// Empty = any agent may claim. Non-empty = only this agent id.
    #[serde(default)]
    pub target_agent: String,
    /// Empty = no group restriction. Non-empty = a `db_agent_groups` id; any
    /// member may claim. Group membership is resolved by the CALLER (which
    /// holds the per-channel store where groups live), not here — this module
    /// stays a pure queue and does not reach across stores.
    #[serde(default)]
    pub target_group: String,
    /// Higher claims first. Ties broken by `created_at` ascending (FIFO).
    #[serde(default)]
    pub priority: i64,
    pub state: String,
    #[serde(default)]
    pub claimed_by: String,
    /// Identity M1b/M3 (SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md
    /// §9.1): the UID (`db_agents.id`) of `target_agent`, resolved once at
    /// the authoring boundary and carried in — spec §5.4, never at claim
    /// time. Since M3, an item with a `target_agent_uid` is claimable by that
    /// identity only. Empty = untargeted, or no UID was carried: the name
    /// path applies.
    #[serde(default)]
    pub target_agent_uid: String,
    /// The claimer's UID — its token's (M4c-1), else carried from its own
    /// `AGENTMUX_AGENT_UID`, else its block's row. Empty when unknown. Since
    /// M4c-2 the holder transitions match it against the caller's UID when
    /// both are known, and `claimed_by` otherwise (`HolderMatch`).
    #[serde(default)]
    pub claimed_by_uid: String,
    /// ms epoch; `None` unless `state == claimed`.
    #[serde(default)]
    pub claim_expires: Option<i64>,
    #[serde(default)]
    pub attempts: i64,
    #[serde(default)]
    pub max_attempts: i64,
    #[serde(default)]
    pub created_by: String,
    /// Identity M4c-1 (SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md
    /// §6.5.9): the enqueuer's UID, taken from the request's `Caller` — its
    /// `X-Agent-Token` — never from a body field. Empty = the enqueue was
    /// Unattributed; never guessed. Dual-written beside `created_by`;
    /// nothing branches on it.
    #[serde(default)]
    pub created_by_uid: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// ms epoch; not claimable before this. `None` = claimable immediately.
    #[serde(default)]
    pub not_before: Option<i64>,
    /// Completion note or failure reason.
    #[serde(default)]
    pub result: String,
}

/// What a caller may filter a claim by. All fields are AND-ed; `None` means
/// "don't constrain on this".
#[derive(Debug, Clone, Default)]
pub struct ClaimFilter {
    /// Only items with this `kind`.
    pub kind: Option<String>,
    /// The claiming agent's own id. Items targeted at a DIFFERENT agent are
    /// excluded; untargeted items stay eligible.
    pub agent_id: String,
    /// The claiming agent's UID (identity M1b/M3). Written to
    /// `claimed_by_uid` on a successful claim. Since M3 it is the ONLY way
    /// into an item that carries a `target_agent_uid`; the `agent_id` name
    /// match applies to items with no UID, until M5.
    pub agent_uid: String,
    /// Group ids this agent belongs to. An item with a `target_group` is
    /// eligible only if its group is in this list. Resolved by the caller.
    pub groups: Vec<String>,
}

pub(super) fn row_to_item(row: &Row) -> rusqlite::Result<WorkItem> {
    Ok(WorkItem {
        id: row.get("id")?,
        title: row.get("title")?,
        payload: row.get("payload")?,
        kind: row.get("kind")?,
        target_agent: row.get("target_agent")?,
        target_group: row.get("target_group")?,
        priority: row.get("priority")?,
        state: row.get("state")?,
        claimed_by: row.get("claimed_by")?,
        target_agent_uid: row.get("target_agent_uid")?,
        claimed_by_uid: row.get("claimed_by_uid")?,
        claim_expires: row.get("claim_expires")?,
        attempts: row.get("attempts")?,
        max_attempts: row.get("max_attempts")?,
        created_by: row.get("created_by")?,
        created_by_uid: row.get("created_by_uid")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        not_before: row.get("not_before")?,
        result: row.get("result")?,
    })
}

/// How a holder-only transition (heartbeat, complete, release) matched the
/// item's holder — identity M4c-2 (spec §6.5.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderMatch {
    /// The row's `claimed_by_uid` is the caller's UID.
    Uid,
    /// The row's `claimed_by` is the request's name: the row or the caller
    /// has no UID, as before M4c-2.
    Name,
}

/// The holder predicates, tried in order. When the row's `claimed_by_uid`
/// and the caller's UID (`?6`) are both known, only the UID decides — a name
/// two agents share no longer lets either drive the other's item. Otherwise
/// the name (`?2`) decides, as it always has: a tokenless holder keeps
/// working. Each is its own conditional UPDATE, so each is a complete
/// authorization on its own; the second runs only when the first matched
/// nothing.
pub(super) const HOLDER_BY_UID: &str = "(claimed_by_uid <> '' AND claimed_by_uid = ?6)";
pub(super) const HOLDER_BY_NAME: &str = "((claimed_by_uid = '' OR ?6 = '') AND claimed_by = ?2)";
/// The holder a lease expiry left behind: only that agent may finish or re-claim until someone else claims.
pub(super) const EXPIRED_BY_UID: &str = "(expired_holder_uid <> '' AND expired_holder_uid = ?6)";
pub(super) const EXPIRED_BY_NAME: &str = "((expired_holder_uid = '' OR ?6 = '') AND expired_holder <> '' AND expired_holder = ?2)";

/// Run a holder-only UPDATE (`sql` renders it around a holder predicate)
/// with the UID predicate, then the name one. Every holder statement binds
/// `?1` id, `?2` the request's name, `?3` the fence and `?6` the caller's UID
/// (`''` when Unattributed).
pub(super) fn holder_update(
    conn: &rusqlite::Connection,
    sql: impl Fn(&str) -> String,
    params: &[&dyn rusqlite::ToSql],
) -> Result<Option<HolderMatch>, StoreError> {
    for (holder, how) in [
        (HOLDER_BY_UID, HolderMatch::Uid),
        (HOLDER_BY_NAME, HolderMatch::Name),
    ] {
        if conn.execute(&sql(holder), params)? > 0 {
            return Ok(Some(how));
        }
    }
    Ok(None)
}

/// Run a holder-or-last-expired-holder UPDATE: the SQL receives `(holder, expired)` predicates.
/// The expired predicate matches only when its own state list allows a lease-expired task.
pub(super) fn holder_or_expired_update(
    conn: &rusqlite::Connection,
    sql: impl Fn(&str, &str) -> String,
    params: &[&dyn rusqlite::ToSql],
) -> Result<Option<HolderMatch>, StoreError> {
    for (holder, expired, how) in [
        (HOLDER_BY_UID, EXPIRED_BY_UID, HolderMatch::Uid),
        (HOLDER_BY_NAME, EXPIRED_BY_NAME, HolderMatch::Name),
    ] {
        if conn.execute(&sql(holder, expired), params)? > 0 {
            return Ok(Some(how));
        }
    }
    Ok(None)
}

pub(super) const COLS: &str = "id, title, payload, kind, target_agent, target_group, priority, state, \
                    claimed_by, claim_expires, attempts, max_attempts, created_by, \
                    created_at, updated_at, not_before, result, \
                    target_agent_uid, claimed_by_uid, created_by_uid";

/// The history line a hand-back writes (`work_queue_hand_back`): who handed the task back is what an
/// unnamed claim of theirs skips it for.
pub const HANDED_BACK_EVENT: &str = "handed_back";

/// What a quota floor lets through: a task aimed at the claimer (the claim already holds only tasks aimed
/// at it or its groups), or with `priority >= floor`. An integer, so it is part of the text safely.
fn floor_exempt(floor: i64) -> String {
    format!("(target_agent_uid <> '' OR target_agent <> '' OR target_group <> '' OR priority >= {floor})")
}

impl Store {
    /// Insert a new `open` item, or `held` when `item.state` says so (Kanban:
    /// a task filed on hold is never claimable, not even for a moment). `id`
    /// is caller-supplied so an enqueue can be made idempotent by the caller
    /// (re-enqueueing the same id is a conflict, not a duplicate).
    pub fn work_queue_enqueue(&self, item: &WorkItem) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        insert_item(&conn, item)
    }

    /// Atomically claim the highest-priority eligible item, or `None` when
    /// nothing is claimable.
    ///
    /// The entire claim is ONE conditional `UPDATE ... RETURNING`. That is what
    /// makes concurrent claims safe: SQLite serializes writers, so exactly one
    /// caller can observe a given row in `open` and transition it. Do NOT
    /// refactor this into a SELECT-then-UPDATE — that reintroduces the
    /// read-modify-write race this shape exists to avoid, and the race is
    /// invisible in single-threaded tests.
    ///
    /// `now_ms` and `lease_ms` are injected rather than read from the clock
    /// here so tests can drive expiry deterministically.
    pub fn work_queue_claim(
        &self,
        filter: &ClaimFilter,
        now_ms: i64,
        lease_ms: i64,
    ) -> Result<Option<WorkItem>, StoreError> {
        self.work_queue_claim_with(filter, now_ms, lease_ms, None)
    }

    /// [`Self::work_queue_claim`] under quota mode (`backend::quota_mode`): with a floor, only a task that is
    /// aimed at this agent or its groups, or with `priority >= floor`, can be taken.
    pub fn work_queue_claim_with(
        &self,
        filter: &ClaimFilter,
        now_ms: i64,
        lease_ms: i64,
        min_priority: Option<i64>,
    ) -> Result<Option<WorkItem>, StoreError> {
        self.work_queue_claim_in(filter, None, now_ms, lease_ms, min_priority)
    }

    /// [`Self::work_queue_claim_with`] on one board (by id), or on every board the claimer sees
    /// when `None`: not an archived one, and not one whose agent list leaves the claimer out.
    pub fn work_queue_claim_in(
        &self,
        filter: &ClaimFilter,
        board_id: Option<&str>,
        now_ms: i64,
        lease_ms: i64,
        min_priority: Option<i64>,
    ) -> Result<Option<WorkItem>, StoreError> {
        let conn = self.conn().lock().unwrap();
        super::work_boards::number_unboarded(&conn)?;
        let sql = Self::claim_sql(filter.groups.len(), min_priority);
        let mut stmt = conn.prepare(&sql)?;
        // Positional binds: ?1 agent_id, ?2 lease expiry, ?3 now, ?4 kind,
        // ?5 agent_uid (SET, and since M3 the uid-target match in WHERE),
        // ?6.. group ids, then the board. ?1 and ?3 are each referenced twice in the SQL (SET +
        // WHERE); numbered parameters make that reuse safe.
        let expires = now_ms + lease_ms;
        let kind_filter = filter.kind.clone().unwrap_or_default();
        let mut binds: Vec<&dyn rusqlite::ToSql> = vec![
            &filter.agent_id,
            &expires,
            &now_ms,
            &kind_filter,
            &filter.agent_uid,
        ];
        for g in &filter.groups {
            binds.push(g);
        }
        let board = board_id.unwrap_or("");
        binds.push(&board);

        let item = stmt
            .query_row(binds.as_slice(), row_to_item)
            .optional()?;
        Ok(item)
    }

    /// The claim statement: `group_count` group ids bind from `?6`, the board right after them.
    fn claim_sql(group_count: usize, min_priority: Option<i64>) -> String {
        let quota = min_priority.map(|n| format!("AND {}", floor_exempt(n))).unwrap_or_default();

        // Group eligibility is an IN-list built from caller-resolved groups.
        // Built as a bound-parameter list (never string-interpolated) so a
        // group id can't inject SQL.
        let group_placeholders: String = if group_count == 0 {
            String::new()
        } else {
            let marks: Vec<String> = (0..group_count).map(|i| format!("?{}", i + 6)).collect();
            format!(" OR target_group IN ({})", marks.join(","))
        };
        let board_mark = format!("?{}", 6 + group_count);

        format!(
            "UPDATE db_work_queue
                SET state = '{claimed}',
                    claimed_by = ?1,
                    claimed_by_uid = ?5,
                    claim_expires = ?2,
                    attempts = attempts + 1,
                    expired_holder = '',
                    expired_holder_uid = '',
                    updated_at = ?3
              WHERE id = (
                    SELECT q.id FROM db_work_queue q
                      LEFT JOIN db_work_cards c ON c.work_id = q.id
                     WHERE state = '{open}'
                       -- Defence in depth (Codex P2 on PR #2898): an item that
                       -- has burned its attempts must never be handed out
                       -- again, however it came to be `open`. release/reap
                       -- both park exhausted rows as `failed` themselves; this
                       -- makes a missed path fail closed rather than becoming
                       -- an infinite claim/release loop.
                       AND attempts < max_attempts
                       AND (not_before IS NULL OR not_before <= ?3)
                       -- Identity M3: an item that carries a target UID is
                       -- claimable by that identity ONLY — never by a
                       -- same-named other (muxreview P1 on PR #3563: the name
                       -- branch must not short-circuit a UID-addressed item).
                       -- Items with no UID (pre-M1b rows, names that did not
                       -- resolve) keep the name path until M5, so a claimer
                       -- with no UID is not locked out of name-targeted work.
                       AND ((target_agent_uid <> '' AND target_agent_uid = ?5)
                            OR (target_agent_uid = ''
                                AND (target_agent = '' OR target_agent = ?1)))
                       AND (target_group = ''{groups})
                       AND (?4 = '' OR kind = ?4)
                       -- A task aimed at no one that this agent handed back as outside its area is
                       -- not offered to it again by an unnamed claim (a claim by number still works).
                       -- One aimed at the agent (moved or retried to it since) is its own again.
                       AND (target_agent_uid <> '' OR target_agent <> ''
                            OR NOT EXISTS (SELECT 1 FROM db_work_events e
                                            WHERE e.work_id = q.id AND e.actor = ?1 AND e.kind = '{handed_back}'))
                       {quota}
                       -- Several boards: not an archived board, nor one whose
                       -- agent list leaves this claimer out; and only the
                       -- board the claim names, when it names one.
                       AND {visible}
                       AND ({board} = '' OR c.board_id = {board})
                       -- Kanban §6.15: not while a task it starts after
                       -- is unfinished.
                       AND NOT {waits}
                     -- Kanban §6.5: an agent's own tasks (the requests it
                     -- filed for later, or the operator gave it) before
                     -- anyone's; then priority; then the operator's order in
                     -- the backlog (a card's rank, in created_at units), else
                     -- the order they were filed.
                     ORDER BY (CASE WHEN target_agent_uid <> '' OR target_agent <> '' THEN 0 ELSE 1 END),
                              priority DESC,
                              (CASE WHEN c.board_id = (SELECT id FROM db_boards WHERE is_default = 1 LIMIT 1) THEN 0 ELSE 1 END),
                              COALESCE(c.rank, created_at) ASC
                     LIMIT 1
              )
              RETURNING {cols}",
            claimed = work_state::CLAIMED,
            open = work_state::OPEN,
            handed_back = HANDED_BACK_EVENT,
            groups = group_placeholders,
            quota = quota,
            visible = super::work_boards::card_visible_to_agent("?1", "?5"),
            board = board_mark,
            waits = super::work_deps::WAITS_ON_UNFINISHED,
            cols = COLS,
        )
    }

    /// How many open tasks `filter` could claim but for the quota floor: the ones the floor holds back.
    pub fn work_queue_held_by_floor(&self, filter: &ClaimFilter, now_ms: i64, floor: i64) -> Result<i64, StoreError> {
        let conn = self.conn().lock().unwrap();
        let group_placeholders: String = if filter.groups.is_empty() {
            String::new()
        } else {
            let marks: Vec<String> = (0..filter.groups.len()).map(|i| format!("?{}", i + 6)).collect();
            format!(" OR target_group IN ({})", marks.join(","))
        };
        let sql = format!(
            "SELECT COUNT(*) FROM db_work_queue q
              WHERE state = '{open}'
                AND attempts < max_attempts
                AND (not_before IS NULL OR not_before <= ?3)
                AND ((target_agent_uid <> '' AND target_agent_uid = ?5)
                     OR (target_agent_uid = '' AND (target_agent = '' OR target_agent = ?1)))
                AND (target_group = ''{groups})
                AND (?4 = '' OR kind = ?4)
                AND NOT {exempt}
                AND NOT {waits}",
            open = work_state::OPEN,
            groups = group_placeholders,
            exempt = floor_exempt(floor),
            waits = super::work_deps::WAITS_ON_UNFINISHED,
        );
        let mut stmt = conn.prepare(&sql)?;
        let expires = now_ms;
        let kind_filter = filter.kind.clone().unwrap_or_default();
        let mut binds: Vec<&dyn rusqlite::ToSql> = vec![&filter.agent_id, &expires, &now_ms, &kind_filter, &filter.agent_uid];
        for g in &filter.groups {
            binds.push(g);
        }
        Ok(stmt.query_row(binds.as_slice(), |r| r.get(0))?)
    }

    /// Extend a live lease.
    ///
    /// `attempt` is the **fence token** — the `attempts` value returned by the
    /// claim this call belongs to. Holder identity alone is NOT sufficient
    /// (Codex P1 on PR #2898): `agent_id` is stable across claims, so after
    /// `expire → reap → the SAME agent reclaims`, a delayed call left over
    /// from the FIRST claim still satisfies a holder-and-state predicate and
    /// would silently operate on the SECOND claim. That is a textbook ABA.
    /// `attempts` increments on every claim, so comparing it fences each claim
    /// instance apart with no extra column.
    pub fn work_queue_heartbeat(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        now_ms: i64,
        lease_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let conn = self.conn().lock().unwrap();
        holder_update(
            &conn,
            |holder| {
                format!(
                    "UPDATE db_work_queue
                        SET claim_expires = ?4, updated_at = ?5
                      WHERE id = ?1 AND {holder} AND attempts = ?3
                        AND state = '{c}'",
                    c = work_state::CLAIMED
                )
            },
            params![id, agent_id, attempt, now_ms + lease_ms, now_ms, caller_uid],
        )
    }

    /// Mark a claimed item finished. Same holder + fence guard as heartbeat —
    /// a stale completion from a previous claim must not close out a newer
    /// one with an old result.
    pub fn work_queue_complete(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        result: &str,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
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
                             OR ({expired} AND state IN ('{open}', '{held}', '{failed}', '{review}')))",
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

    /// Give a claim back voluntarily.
    ///
    /// `attempts` is NOT decremented — a release still consumed an attempt.
    /// And once those attempts are exhausted the item goes to `failed`, not
    /// back to `open` (Codex P2 on PR #2898): reopening unconditionally let a
    /// hot-potato item cycle claim→release→claim forever, because the reaper
    /// only parks rows that are still `claimed` and a released row isn't. That
    /// silently defeated the documented attempt bound for exactly the case the
    /// bound exists for.
    ///
    /// Fenced by `attempt` for the same ABA reason as `work_queue_heartbeat`.
    pub fn work_queue_release(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        reason: &str,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let conn = self.conn().lock().unwrap();
        holder_update(
            &conn,
            |holder| {
                format!(
                    "UPDATE db_work_queue
                        SET state = CASE WHEN attempts >= max_attempts
                                         THEN '{failed}' ELSE '{open}' END,
                            claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                            expired_holder = '', expired_holder_uid = '',
                            result = ?4, updated_at = ?5
                      WHERE id = ?1 AND {holder} AND attempts = ?3
                        AND state = '{c}'",
                    failed = work_state::FAILED,
                    open = work_state::OPEN,
                    c = work_state::CLAIMED
                )
            },
            params![id, agent_id, attempt, reason, now_ms, caller_uid],
        )
    }

    /// Hand a claim back because the task is not this agent's to do (outside its area): the task goes
    /// back to the pool open, and the attempt the claim took is given back, so a hand-back never parks
    /// it as `failed`. It is not a failure of the work: no work began. The caller writes the
    /// [`HANDED_BACK_EVENT`] history line, written in the same transaction as the update: it is what keeps
    /// an unnamed claim from offering the task to the same agent again, so it never exists without the
    /// hand-back or the hand-back without it.
    ///
    /// Fenced by `attempt`, as [`Self::work_queue_release`] is: the next claim takes the same number,
    /// but never from the holder this one was.
    pub fn work_queue_hand_back(
        &self,
        id: &str,
        agent_id: &str,
        caller_uid: &str,
        attempt: i64,
        reason: &str,
        now_ms: i64,
    ) -> Result<Option<HolderMatch>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let tx = conn.unchecked_transaction()?;
        let matched = holder_update(
            &tx,
            |holder| {
                format!(
                    "UPDATE db_work_queue
                        SET state = '{open}', attempts = MAX(attempts - 1, 0),
                            claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                            expired_holder = '', expired_holder_uid = '',
                            result = ?4, updated_at = ?5
                      WHERE id = ?1 AND {holder} AND attempts = ?3
                        AND state = '{c}'",
                    open = work_state::OPEN,
                    c = work_state::CLAIMED
                )
            },
            params![id, agent_id, attempt, reason, now_ms, caller_uid],
        )?;
        if matched.is_some() {
            let body: String = crate::backend::reactive::sanitize::sanitize_message(reason.trim()).chars().take(500).collect();
            tx.execute(
                "INSERT INTO db_work_events (work_id, at, actor, actor_kind, kind, from_state, to_state, body)
                 VALUES (?1, ?2, ?3, 'agent', ?4, ?5, ?6, ?7)",
                params![id, now_ms, agent_id, HANDED_BACK_EVENT, work_state::CLAIMED, work_state::OPEN, body],
            )?;
        }
        tx.commit()?;
        Ok(matched)
    }

    /// Reclaim every item whose lease expired: to Review with its holder while a pull request of it is open, else back to
    /// `open`, or once `attempts >= max_attempts` to `held` when it has a pull request or its holder's progress (a person
    /// decides what is left, and the card says why), else to `failed`.
    ///
    /// Returns `(reopened, failed)`. Safe to call on any interval; it is
    /// idempotent because an already-reaped row is no longer `claimed`.
    pub fn work_queue_reap(&self, now_ms: i64) -> Result<(usize, usize), StoreError> {
        let conn = self.conn().lock().unwrap();
        super::work_queue_review::expired_with_open_pr_to_review(&conn, now_ms)?;
        // Park the poison items FIRST — otherwise the reopen below would put a
        // row that has already exhausted its attempts back into the pool for
        // one more doomed round-trip.
        // A task that ran out of claims because its holder was not running, but that has work on it, is not a failure:
        // held, with the reason on the card. One attempt is added, never taken back (the attempt number fences a claim's own calls), so lifting the hold lets someone claim it again.
        let merged = "EXISTS (SELECT 1 FROM db_work_card_prs p
                               WHERE p.work_id = db_work_queue.id AND p.merged_at IS NOT NULL AND p.unlinked = 0)
                      OR EXISTS (SELECT 1 FROM db_work_prs p WHERE p.work_id = db_work_queue.id AND p.merged_at IS NOT NULL)";
        // A merge may never be recorded (a pull request linked after it merged), so the link alone counts too.
        let started = "EXISTS (SELECT 1 FROM db_work_card_prs p WHERE p.work_id = db_work_queue.id AND p.unlinked = 0)
                       OR EXISTS (SELECT 1 FROM db_work_cards c
                                   WHERE c.work_id = db_work_queue.id AND (c.note <> '' OR c.checklist NOT IN ('', '[]')))";
        for (has_work, why) in [(merged, LEASE_EXPIRED_MERGED), (started, LEASE_EXPIRED_STARTED)] {
            conn.execute(
                &format!(
                    "UPDATE db_work_queue
                        SET state = '{held}', claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                            expired_holder = claimed_by, expired_holder_uid = claimed_by_uid,
                            result = CASE WHEN result = '' THEN '{why}' ELSE result END,
                            max_attempts = MAX(max_attempts, attempts + 1),
                            updated_at = ?1
                      WHERE state = '{c}' AND claim_expires IS NOT NULL
                        AND claim_expires <= ?1 AND attempts >= max_attempts
                        AND ({has_work})",
                    held = work_state::HELD,
                    c = work_state::CLAIMED
                ),
                params![now_ms],
            )?;
        }
        let failed = conn.execute(
            &format!(
                "UPDATE db_work_queue
                    SET state = '{failed}', claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                        expired_holder = claimed_by, expired_holder_uid = claimed_by_uid,
                        result = CASE WHEN result = '' THEN 'lease expired; max_attempts exhausted' ELSE result END,
                        updated_at = ?1
                  WHERE state = '{c}' AND claim_expires IS NOT NULL
                    AND claim_expires <= ?1 AND attempts >= max_attempts",
                failed = work_state::FAILED,
                c = work_state::CLAIMED
            ),
            params![now_ms],
        )?;
        let reopened = conn.execute(
            &format!(
                "UPDATE db_work_queue
                    SET state = '{open}', claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                        expired_holder = claimed_by, expired_holder_uid = claimed_by_uid, updated_at = ?1
                  WHERE state = '{c}' AND claim_expires IS NOT NULL
                    AND claim_expires <= ?1",
                open = work_state::OPEN,
                c = work_state::CLAIMED
            ),
            params![now_ms],
        )?;
        Ok((reopened, failed))
    }

    /// Explicitly abandon an item regardless of holder (operator action).
    pub fn work_queue_cancel(&self, id: &str, reason: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n = conn.execute(
            &format!(
                "UPDATE db_work_queue
                    SET state = '{cancelled}', claimed_by = '', claimed_by_uid = '', claim_expires = NULL,
                        expired_holder = '', expired_holder_uid = '',
                        result = ?2, updated_at = ?3
                  WHERE id = ?1 AND state IN ('{open}','{c}','{held}','{blocked}','{review}')",
                cancelled = work_state::CANCELLED,
                open = work_state::OPEN,
                c = work_state::CLAIMED,
                held = work_state::HELD,
                blocked = work_state::BLOCKED,
                review = work_state::REVIEW,
            ),
            params![id, reason, now_ms],
        )?;
        Ok(n > 0)
    }

    pub fn work_queue_get(&self, id: &str) -> Result<Option<WorkItem>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let item = conn
            .query_row(
                &format!("SELECT {COLS} FROM db_work_queue WHERE id = ?1"),
                params![id],
                row_to_item,
            )
            .optional()?;
        Ok(item)
    }

    /// List items, newest-updated first. `state` empty = all states.
    /// Every item currently claimed by this agent — by name, or by UID when
    /// one is given — with no row cap. A superset of the store's holder rule
    /// (`HOLDER_BY_UID`); callers narrow it with the exact rule. Used when an
    /// agent quits, to release its claims at once (SPEC_AGENT_SELF_QUIT §4.3):
    /// a capped fleet-wide list could miss them on a busy queue.
    pub fn work_queue_claimed_by(&self, agent_id: &str, uid: &str) -> Result<Vec<WorkItem>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_work_queue
              WHERE state = ?1
                AND ((?2 != '' AND claimed_by = ?2) OR (?3 != '' AND claimed_by_uid = ?3))"
        ))?;
        let rows = stmt.query_map(params![work_state::CLAIMED, agent_id, uid], row_to_item)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// How many tasks are assigned to or held by this agent and not finished: open (also one that is not claimable yet, for a later
    /// time or after another task), claimed, held, blocked on a question, or waiting in review. By name or by UID, as
    /// [`work_queue_claimed_by`](Self::work_queue_claimed_by) matches a holder. What retiring an agent asks.
    pub fn work_queue_unfinished_for(&self, agent_id: &str, uid: &str) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM db_work_queue
              WHERE state IN ('open', 'claimed', 'held', 'blocked', 'review')
                AND ((?2 != '' AND (target_agent_uid = ?2 OR claimed_by_uid = ?2))
                  OR (?1 != '' AND ((target_agent_uid = '' AND target_agent = ?1) OR claimed_by = ?1)))",
            params![agent_id, uid],
            |r| r.get(0),
        )?;
        Ok(n.max(0) as usize)
    }

    /// The newest task of `kind` that is still open (not done, failed or
    /// cancelled) whose text starts with `prefix`. Looks at every such task, not a
    /// window of the latest ones.
    pub fn work_queue_find_open_with_prefix(&self, kind: &str, prefix: &str) -> Result<Option<WorkItem>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_work_queue
              WHERE kind = ?1
                AND state IN ('open', 'claimed', 'held', 'blocked', 'review')
                AND substr(payload, 1, length(?2)) = ?2
              ORDER BY created_at DESC
              LIMIT 1"
        ))?;
        let mut rows = stmt.query_map(params![kind, prefix], row_to_item)?;
        rows.next().transpose().map_err(Into::into)
    }

    pub fn work_queue_list(&self, state: &str, limit: usize) -> Result<Vec<WorkItem>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM db_work_queue
              WHERE (?1 = '' OR state = ?1)
              ORDER BY updated_at DESC, created_at DESC
              LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![state, limit as i64], row_to_item)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}

/// Insert a new task's row: `open`, or `held` when filed on hold. Also used
/// inside the dependency transaction (`work_deps::work_queue_enqueue_after`).
pub(crate) fn insert_item(conn: &rusqlite::Connection, item: &WorkItem) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO db_work_queue
            (id, title, payload, kind, target_agent, target_group, priority, state,
             claimed_by, claim_expires, attempts, max_attempts, created_by,
             created_at, updated_at, not_before, result,
             target_agent_uid, claimed_by_uid, created_by_uid)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,'',?19)",
        params![
            item.id, item.title, item.payload, item.kind, item.target_agent,
            item.target_group, item.priority,
            if item.state == work_state::HELD { work_state::HELD } else { work_state::OPEN }, "",
            None::<i64>, 0i64, if item.max_attempts > 0 { item.max_attempts } else { 3 },
            item.created_by, item.created_at, item.updated_at, item.not_before, "",
            item.target_agent_uid, item.created_by_uid,
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (Store, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
        (s, dir)
    }

    fn item(id: &str, title: &str) -> WorkItem {
        WorkItem {
            id: id.into(),
            title: title.into(),
            payload: "do the thing".into(),
            kind: String::new(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: work_state::OPEN.into(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: "tester".into(),
            created_by_uid: String::new(),
            created_at: 1000,
            updated_at: 1000,
            not_before: None,
            result: String::new(),
        }
    }

    fn any(agent: &str) -> ClaimFilter {
        ClaimFilter {
            kind: None,
            agent_id: agent.into(),
            agent_uid: String::new(),
            groups: vec![],
        }
    }

    /// Quota mode: an unnamed claim takes only a task aimed at the claimer, or at or above
    /// the floor; with no floor everything open is still taken in priority order.
    #[test]
    fn a_floor_leaves_low_priority_open_work_to_a_claim_by_id() {
        let (s, _d) = store();
        let mut low = item("low", "chore");
        low.priority = 0;
        let mut high = item("high", "fix");
        high.priority = 2;
        let mut mine = item("mine", "my own");
        mine.target_agent = "agent1".into();
        for i in [&low, &high, &mine] {
            s.work_queue_enqueue(i).unwrap();
        }
        let first = s.work_queue_claim_with(&any("agent1"), 2000, 60_000, Some(1)).unwrap().unwrap();
        assert_eq!(first.id, "mine", "its own first");
        let second = s.work_queue_claim_with(&any("agent1"), 2000, 60_000, Some(1)).unwrap().unwrap();
        assert_eq!(second.id, "high", "at or above the floor");
        assert!(s.work_queue_claim_with(&any("agent1"), 2000, 60_000, Some(1)).unwrap().is_none(), "the chore is held back");
        assert_eq!(s.work_queue_held_by_floor(&any("agent1"), 2000, 1).unwrap(), 1, "and the count says so");
        let third = s.work_queue_claim_with(&any("agent1"), 2000, 60_000, None).unwrap().unwrap();
        assert_eq!(third.id, "low", "no floor: everything open");
        assert_eq!(s.work_queue_held_by_floor(&any("agent1"), 2000, 1).unwrap(), 0, "nothing left to hold back");
    }

    /// A low-priority task aimed at one of the claimer's groups is its own work, not held back.
    #[test]
    fn a_floor_does_not_hold_back_work_aimed_at_the_claimers_group() {
        let (s, _d) = store();
        let mut grouped = item("grouped", "for the group");
        grouped.target_group = "g1".into();
        grouped.priority = 0;
        s.work_queue_enqueue(&grouped).unwrap();
        let member = ClaimFilter { kind: None, agent_id: "agent1".into(), agent_uid: String::new(), groups: vec!["g1".into()] };
        assert_eq!(s.work_queue_held_by_floor(&member, 2000, 1).unwrap(), 0);
        assert_eq!(s.work_queue_claim_with(&member, 2000, 60_000, Some(1)).unwrap().unwrap().id, "grouped");
    }

    /// An agent that quits releases its claims at once (SPEC_AGENT_SELF_QUIT
    /// §4.3). The lookup is scoped to it, with no cap: a fleet-wide list
    /// capped at N could drop its claims on a busy queue (ReAgent P2, #3779).
    #[test]
    fn claimed_by_finds_all_of_one_agents_claims_and_nothing_else() {
        let (s, _d) = store();
        for i in 0..5 {
            s.work_queue_enqueue(&item(&format!("w{i}"), "t")).unwrap();
        }
        let claim_as = |agent: &str, uid: &str| {
            let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: uid.into(), groups: vec![] };
            s.work_queue_claim(&f, 2000, 120_000).unwrap().expect("an open item");
        };
        claim_as("Lark", "uid-lark");
        claim_as("Lark", "uid-lark");
        claim_as("Korp", "uid-korp");
        let lark = s.work_queue_claimed_by("Lark", "uid-lark").unwrap();
        assert_eq!(lark.len(), 2);
        assert!(lark.iter().all(|w| w.claimed_by == "Lark" && w.state == work_state::CLAIMED));
        assert_eq!(s.work_queue_claimed_by("Nobody", "").unwrap().len(), 0);
        assert_eq!(s.work_queue_claimed_by("", "").unwrap().len(), 0, "no identity: nothing");
    }

    // ---- identity M1b: the UID columns are written and round-trip --------

    /// Positive case first: both UID columns round-trip. `target_agent_uid`
    /// is what the enqueuer carried; `claimed_by_uid` is what the claimer
    /// carried.
    #[test]
    fn uid_columns_are_written_at_enqueue_and_claim_and_round_trip() {
        let (s, _d) = store();
        let mut w = item("w-uid", "targeted");
        w.target_agent = "agenty-2".into();
        w.target_agent_uid = "4f3c-a91".into();
        s.work_queue_enqueue(&w).unwrap();

        let stored = s.work_queue_get("w-uid").unwrap().unwrap();
        assert_eq!(stored.target_agent_uid, "4f3c-a91");
        assert_eq!(stored.claimed_by_uid, "", "unclaimed: no claimer uid");

        let filter = ClaimFilter {
            kind: None,
            agent_id: "agenty-2".into(),
            agent_uid: "4f3c-a91".into(),
            groups: vec![],
        };
        let claimed = s.work_queue_claim(&filter, 2000, 60_000).unwrap().unwrap();
        assert_eq!(claimed.claimed_by, "agenty-2");
        assert_eq!(claimed.claimed_by_uid, "4f3c-a91");
        assert_eq!(claimed.target_agent_uid, "4f3c-a91");
    }

    /// Identity M4c-1: the enqueuer's UID is stored beside `created_by` and
    /// read back by every read path (get, claim's RETURNING, list).
    #[test]
    fn created_by_uid_round_trips_through_enqueue_claim_and_list() {
        let (s, _d) = store();
        let mut w = item("w-cbu", "attributed");
        w.created_by_uid = "uid-enqueuer".into();
        s.work_queue_enqueue(&w).unwrap();
        let mut later = item("w-cbu-none", "unattributed");
        later.created_at = 1001;
        s.work_queue_enqueue(&later).unwrap();

        let stored = s.work_queue_get("w-cbu").unwrap().unwrap();
        assert_eq!(stored.created_by, "tester");
        assert_eq!(stored.created_by_uid, "uid-enqueuer");
        assert_eq!(
            s.work_queue_get("w-cbu-none")
                .unwrap()
                .unwrap()
                .created_by_uid,
            ""
        );

        let claimed = s
            .work_queue_claim(&any("a1"), 2000, 60_000)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, "w-cbu");
        assert_eq!(claimed.created_by_uid, "uid-enqueuer");
        let listed = s.work_queue_list("", 10).unwrap();
        assert!(listed
            .iter()
            .any(|i| i.id == "w-cbu" && i.created_by_uid == "uid-enqueuer"));
    }

    /// Identity M3: an item addressed by UID is claimable by the agent with
    /// that UID even if its name differs from `target_agent` (a rename), and
    /// NOT by a different agent that happens to carry the same name.
    #[test]
    fn a_uid_targeted_item_is_claimable_by_uid_and_not_by_a_same_named_other() {
        let (s, _d) = store();
        let mut w = item("w-by-uid", "for agenty-3 specifically");
        w.target_agent = "AgentY".into();
        w.target_agent_uid = "4f3c-a91".into();
        s.work_queue_enqueue(&w).unwrap();

        // The EXACT same display name, different identity: not eligible.
        // The name branch must not short-circuit a UID-addressed item
        // (ReAgent P1 on #3563 — an earlier version of this test used a
        // different-case name, which dodged the case-sensitive `=`).
        let impostor = ClaimFilter {
            kind: None,
            agent_id: "AgentY".into(),
            agent_uid: "9b2e-7d4".into(),
            groups: vec![],
        };
        assert!(s.work_queue_claim(&impostor, 2000, 60_000).unwrap().is_none());
        // The exact name with NO uid at all is not enough either: a
        // UID-addressed item is claimable by identity only. (A claimer that
        // registered name-only before its row existed is locked out of its
        // own UID-targeted work until it carries the UID — recorded.)
        let nameless = ClaimFilter {
            kind: None,
            agent_id: "AgentY".into(),
            agent_uid: String::new(),
            groups: vec![],
        };
        assert!(s.work_queue_claim(&nameless, 2000, 60_000).unwrap().is_none());

        // The right identity under a NEW display name still claims it.
        let renamed = ClaimFilter {
            kind: None,
            agent_id: "Renamed".into(),
            agent_uid: "4f3c-a91".into(),
            groups: vec![],
        };
        let got = s.work_queue_claim(&renamed, 2000, 60_000).unwrap().unwrap();
        assert_eq!(got.id, "w-by-uid");
        assert_eq!(got.claimed_by_uid, "4f3c-a91");
    }

    /// No reader changes (spec §9.1 M1): a claimer that carries no UID — a
    /// pre-M1a spawn, a quick-launch pane — is still eligible exactly as
    /// before, and the column simply stays empty.
    #[test]
    fn a_claimer_without_a_uid_still_claims_and_leaves_the_column_empty() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w-nouid", "open to all"))
            .unwrap();
        let claimed = s
            .work_queue_claim(&any("agentx"), 2000, 60_000)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.claimed_by, "agentx");
        assert_eq!(claimed.claimed_by_uid, "");
    }

    /// Every path that clears `claimed_by` clears `claimed_by_uid` with it —
    /// release, reap, cancel. A UID left behind on an `open` row would be a
    /// stale claim of a claimer that no longer holds it, which is exactly the
    /// "derive state from what was previously stored" defect spec §10
    /// constraint 2 forbids.
    #[test]
    fn release_reap_and_cancel_clear_the_claimer_uid_with_the_claimer() {
        let (s, _d) = store();
        let filter = ClaimFilter {
            kind: None,
            agent_id: "a1".into(),
            agent_uid: "uid-a1".into(),
            groups: vec![],
        };

        // release
        s.work_queue_enqueue(&item("w-rel", "release me")).unwrap();
        let c = s.work_queue_claim(&filter, 2000, 60_000).unwrap().unwrap();
        assert_eq!(c.claimed_by_uid, "uid-a1");
        assert!(s
            .work_queue_release("w-rel", "a1", "", c.attempts, "later", 3000)
            .unwrap()
            .is_some());
        assert_eq!(
            s.work_queue_get("w-rel").unwrap().unwrap().claimed_by_uid,
            ""
        );
        // Out of the pool, so the next section's claim cannot pick it up
        // (released rows return to `open` with their original created_at).
        assert!(s.work_queue_cancel("w-rel", "section done", 3100).unwrap());

        // reap (lease expired)
        s.work_queue_enqueue(&item("w-reap", "reap me")).unwrap();
        let c = s.work_queue_claim(&filter, 4000, 10).unwrap();
        assert_eq!(c.unwrap().id, "w-reap");
        s.work_queue_reap(5000).unwrap();
        let reaped = s.work_queue_get("w-reap").unwrap().unwrap();
        assert_eq!(reaped.claimed_by, "");
        assert_eq!(reaped.claimed_by_uid, "");
        assert!(s.work_queue_cancel("w-reap", "section done", 5100).unwrap());

        // cancel
        s.work_queue_enqueue(&item("w-can", "cancel me")).unwrap();
        s.work_queue_claim(&filter, 6000, 60_000).unwrap().unwrap();
        assert!(s.work_queue_cancel("w-can", "operator", 7000).unwrap());
        assert_eq!(
            s.work_queue_get("w-can").unwrap().unwrap().claimed_by_uid,
            ""
        );
    }

    #[test]
    fn claim_returns_none_on_an_empty_queue() {
        let (s, _d) = store();
        assert!(s.work_queue_claim(&any("a1"), 2000, 60_000).unwrap().is_none());
    }

    /// The core guarantee: two agents racing for one item must not both get
    /// it. Single-threaded here, but it drives the same conditional-UPDATE
    /// path concurrency relies on — a SELECT-then-UPDATE refactor fails this.
    #[test]
    fn one_item_can_only_be_claimed_once() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w1", "only one")).unwrap();

        let first = s.work_queue_claim(&any("a1"), 2000, 60_000).unwrap();
        let second = s.work_queue_claim(&any("a2"), 2000, 60_000).unwrap();

        assert_eq!(first.map(|i| i.id), Some("w1".to_string()));
        assert!(second.is_none(), "a second claimant must not get the same item");
    }

    #[test]
    fn claim_prefers_higher_priority_then_older_first() {
        let (s, _d) = store();
        let mut low = item("low", "low");
        low.priority = 0;
        low.created_at = 10;
        let mut high = item("high", "high");
        high.priority = 5;
        high.created_at = 99;
        let mut old = item("old", "old");
        old.priority = 5;
        old.created_at = 50;
        s.work_queue_enqueue(&low).unwrap();
        s.work_queue_enqueue(&high).unwrap();
        s.work_queue_enqueue(&old).unwrap();

        // priority 5 beats 0; within priority 5, created_at 50 beats 99.
        assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "old");
        assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "high");
        assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "low");
    }

    #[test]
    fn not_before_defers_an_item_until_its_time() {
        let (s, _d) = store();
        let mut later = item("later", "later");
        later.not_before = Some(5_000);
        s.work_queue_enqueue(&later).unwrap();

        assert!(
            s.work_queue_claim(&any("a"), 4_999, 60_000).unwrap().is_none(),
            "must not be claimable before not_before"
        );
        assert!(
            s.work_queue_claim(&any("a"), 5_000, 60_000).unwrap().is_some(),
            "claimable exactly at not_before"
        );
    }

    #[test]
    fn a_targeted_item_is_only_claimable_by_its_target() {
        let (s, _d) = store();
        let mut t = item("t", "for a2");
        t.target_agent = "a2".into();
        s.work_queue_enqueue(&t).unwrap();

        assert!(s.work_queue_claim(&any("a1"), 2000, 60_000).unwrap().is_none());
        assert_eq!(s.work_queue_claim(&any("a2"), 2000, 60_000).unwrap().unwrap().id, "t");
    }

    #[test]
    fn a_group_targeted_item_is_claimable_only_by_a_member() {
        let (s, _d) = store();
        let mut g = item("g", "for reviewers");
        g.target_group = "reviewers".into();
        s.work_queue_enqueue(&g).unwrap();

        let outsider = ClaimFilter {
            kind: None,
            agent_id: "a1".into(),
            agent_uid: String::new(),
            groups: vec!["writers".into()],
        };
        let member = ClaimFilter {
            kind: None,
            agent_id: "a2".into(),
            agent_uid: String::new(),
            groups: vec!["reviewers".into()],
        };

        assert!(s.work_queue_claim(&outsider, 2000, 60_000).unwrap().is_none());
        assert_eq!(s.work_queue_claim(&member, 2000, 60_000).unwrap().unwrap().id, "g");
    }

    /// An agent with NO groups must still claim untargeted work — the
    /// empty-group path builds a different SQL string, so it needs its own
    /// coverage rather than being assumed equivalent to the group path.
    #[test]
    fn an_agent_with_no_groups_can_still_claim_untargeted_work() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("free", "anyone")).unwrap();
        assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "free");
    }

    #[test]
    fn kind_filter_narrows_the_claim() {
        let (s, _d) = store();
        let mut review = item("r", "review");
        review.kind = "review".into();
        let mut repro = item("p", "repro");
        repro.kind = "repro".into();
        s.work_queue_enqueue(&review).unwrap();
        s.work_queue_enqueue(&repro).unwrap();

        let f = ClaimFilter {
            kind: Some("repro".into()),
            agent_id: "a".into(),
            agent_uid: String::new(),
            groups: vec![],
        };
        assert_eq!(s.work_queue_claim(&f, 2000, 60_000).unwrap().unwrap().id, "p");
    }

    #[test]
    fn heartbeat_and_complete_are_holder_only() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "held")).unwrap();
        let c = s.work_queue_claim(&any("owner"), 2000, 60_000).unwrap().unwrap();

        assert!(s.work_queue_heartbeat("w", "impostor", "", c.attempts, 3000, 60_000).unwrap().is_none());
        assert!(s.work_queue_heartbeat("w", "owner", "", c.attempts, 3000, 60_000).unwrap().is_some());

        assert!(s.work_queue_complete("w", "impostor", "", c.attempts, "nope", 4000).unwrap().is_none());
        assert!(s.work_queue_complete("w", "owner", "", c.attempts, "shipped", 4000).unwrap().is_some());

        let done = s.work_queue_get("w").unwrap().unwrap();
        assert_eq!(done.state, work_state::DONE);
        assert_eq!(done.result, "shipped");
        assert!(done.claim_expires.is_none());
    }

    /// Identity M4c-2 (spec §6.5.9), the colliding-names fixture: two
    /// agents both answer to `agenty`. When the row and the caller both have
    /// a UID, only the UID decides; otherwise the name does, as before.
    #[test]
    fn a_holder_is_matched_by_uid_when_both_are_known() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "held")).unwrap();
        let mut by_y = any("agenty");
        by_y.agent_uid = "uid-y".into();
        let c = s.work_queue_claim(&by_y, 2000, 60_000).unwrap().unwrap();
        let n = c.attempts;

        // The other `agenty`, attributed: its name matches, its UID does not.
        assert_eq!(s.work_queue_heartbeat("w", "agenty", "uid-y2", n, 3000, 60_000).unwrap(), None);
        assert_eq!(s.work_queue_complete("w", "agenty", "uid-y2", n, "no", 3000).unwrap(), None);
        assert_eq!(s.work_queue_release("w", "agenty", "uid-y2", n, "no", 3000).unwrap(), None);
        // The holder's UID decides, whatever name the request carries.
        assert_eq!(
            s.work_queue_heartbeat("w", "AgentY", "uid-y", n, 3000, 60_000).unwrap(),
            Some(HolderMatch::Uid)
        );
        // An Unattributed request keeps the name path.
        assert_eq!(
            s.work_queue_heartbeat("w", "agenty", "", n, 3000, 60_000).unwrap(),
            Some(HolderMatch::Name)
        );
        assert_eq!(s.work_queue_heartbeat("w", "AgentY", "", n, 3000, 60_000).unwrap(), None);
        assert_eq!(
            s.work_queue_complete("w", "AgentY", "uid-y", n, "done", 4000).unwrap(),
            Some(HolderMatch::Uid)
        );
        assert_eq!(s.work_queue_get("w").unwrap().unwrap().result, "done");

        // A row claimed with no UID keeps the name path for an attributed
        // caller too.
        s.work_queue_enqueue(&item("w2", "held by name")).unwrap();
        let c = s.work_queue_claim(&any("agenty"), 5000, 60_000).unwrap().unwrap();
        assert_eq!(c.claimed_by_uid, "");
        assert_eq!(
            s.work_queue_release("w2", "agenty", "uid-y2", c.attempts, "back", 6000).unwrap(),
            Some(HolderMatch::Name)
        );
        assert_eq!(s.work_queue_get("w2").unwrap().unwrap().state, work_state::OPEN);
    }

    /// Codex P1 on PR #2898 — the ABA case. `agent_id` is stable across
    /// claims, so after expire → reap → *the same agent* reclaims, a delayed
    /// call left over from the FIRST claim satisfies any holder-and-state
    /// predicate and would operate on the SECOND claim. The `attempts` fence
    /// is what separates the two claim instances.
    #[test]
    fn a_stale_call_from_a_previous_claim_cannot_touch_the_new_one() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "reclaimed by the same agent")).unwrap();

        let first = s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
        assert_eq!(first.attempts, 1);
        assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));

        // SAME agent id picks it up again — the whole point of the case.
        let second = s.work_queue_claim(&any("a1"), 3_000, 60_000).unwrap().unwrap();
        assert_eq!(second.attempts, 2, "the reclaim is a distinct claim instance");

        // Everything below is the FIRST claim's fence arriving late.
        assert!(
            s.work_queue_complete("w", "a1", "", first.attempts, "stale result", 4_000).unwrap().is_none(),
            "a stale completion must not close out the newer claim"
        );
        assert!(
            s.work_queue_heartbeat("w", "a1", "", first.attempts, 4_000, 60_000).unwrap().is_none(),
            "a stale heartbeat must not extend the newer claim"
        );
        assert!(
            s.work_queue_release("w", "a1", "", first.attempts, "stale release", 4_000).unwrap().is_none(),
            "a stale release must not reopen the newer claim"
        );

        let live = s.work_queue_get("w").unwrap().unwrap();
        assert_eq!(live.state, work_state::CLAIMED, "the second claim is untouched");
        assert_eq!(live.result, "");

        // And the CURRENT fence still works.
        assert!(s.work_queue_complete("w", "a1", "", second.attempts, "real result", 5_000).unwrap().is_some());
        assert_eq!(s.work_queue_get("w").unwrap().unwrap().result, "real result");
    }

    /// The issue-#2518 lesson: a claimant that dies must not hold the row
    /// forever.
    #[test]
    fn reap_returns_an_expired_lease_to_the_pool() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "abandoned")).unwrap();
        s.work_queue_claim(&any("ghost"), 1_000, 5_000).unwrap().unwrap(); // expires 6000

        assert_eq!(s.work_queue_reap(5_999).unwrap(), (0, 0), "not yet expired");
        assert_eq!(s.work_queue_reap(6_000).unwrap(), (1, 0), "expired at the boundary");

        let back = s.work_queue_get("w").unwrap().unwrap();
        assert_eq!(back.state, work_state::OPEN);
        assert_eq!(back.claimed_by, "");
        assert_eq!(back.attempts, 1, "the dead attempt is still counted");
        assert!(s.work_queue_claim(&any("someone-else"), 7_000, 60_000).unwrap().is_some());
    }

    /// A holder whose lease ran out can still complete its own task while nobody else has claimed it since,
    /// with the attempt number of that expired claim.
    #[test]
    fn a_lease_expired_task_can_be_completed_by_its_last_holder() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "expired")).unwrap();
        let c = s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
        assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));

        assert!(s.work_queue_complete("w", "a2", "", c.attempts, "not yours", 3_000).unwrap().is_none());
        assert!(s.work_queue_complete("w", "a1", "", c.attempts, "done", 3_000).unwrap().is_some());
        assert_eq!(s.work_queue_get("w").unwrap().unwrap().state, work_state::DONE);
    }

    /// A lease-expired task parked failed by its last attempt can still be re-claimed by that same agent,
    /// with a new attempt number.
    #[test]
    fn a_lease_expired_failed_task_can_be_reclaimed_by_its_last_holder() {
        let (s, _d) = store();
        let mut once = item("w", "one attempt");
        once.max_attempts = 1;
        s.work_queue_enqueue(&once).unwrap();
        let c = s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
        assert_eq!(s.work_queue_reap(2_000).unwrap(), (0, 1), "the only attempt expired");

        assert!(s.work_claim_expired("w", &any("a2"), 3_000, 60_000).unwrap().is_none(), "someone else cannot reclaim it");
        let (again, from) = s.work_claim_expired("w", &any("a1"), 3_000, 60_000).unwrap().expect("the last holder re-claims");
        assert_eq!((from.as_str(), again.state.as_str()), (work_state::FAILED, work_state::CLAIMED));
        assert_eq!(again.attempts, c.attempts + 1, "a new attempt fences the expired claim");
        assert_eq!(again.max_attempts, c.attempts + 1, "the claim got the attempt it needed");
        assert!(s.work_queue_complete("w", "a1", "", again.attempts, "done", 4_000).unwrap().is_some());
    }

    /// A claim by anyone else after the expiry ends the old holder's right to finish it.
    #[test]
    fn a_new_claim_after_expiry_ends_the_last_holders_right_to_finish() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "taken again")).unwrap();
        let first = s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
        assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));
        let second = s.work_queue_claim(&any("a2"), 3_000, 60_000).unwrap().unwrap();

        assert!(s.work_queue_complete("w", "a1", "", first.attempts, "stale", 4_000).unwrap().is_none());
        assert!(s.work_queue_complete("w", "a2", "", second.attempts, "done", 4_000).unwrap().is_some());
    }

    /// A poison item that crashes every taker must eventually stop cycling.
    /// This also pins the ordering INSIDE `work_queue_reap`: if the reopen
    /// pass ran before the fail pass, an already-exhausted row would be handed
    /// out for one more doomed round-trip.
    #[test]
    fn a_poison_item_is_parked_as_failed_once_attempts_are_exhausted() {
        let (s, _d) = store();
        let mut poison = item("p", "kills takers");
        poison.max_attempts = 2;
        s.work_queue_enqueue(&poison).unwrap();

        s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
        assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));

        s.work_queue_claim(&any("a2"), 3_000, 1_000).unwrap().unwrap();
        let (reopened, failed) = s.work_queue_reap(4_000).unwrap();
        assert_eq!((reopened, failed), (0, 1), "second expiry exhausts max_attempts");

        let dead = s.work_queue_get("p").unwrap().unwrap();
        assert_eq!(dead.state, work_state::FAILED);
        assert!(
            s.work_queue_claim(&any("a3"), 5_000, 60_000).unwrap().is_none(),
            "a failed item must never be handed out again"
        );
    }

    #[test]
    fn release_returns_the_item_but_keeps_the_attempt() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "hot potato")).unwrap();
        let c = s.work_queue_claim(&any("a1"), 1_000, 60_000).unwrap().unwrap();

        assert!(s.work_queue_release("w", "impostor", "", c.attempts, "not mine", 2_000).unwrap().is_none());
        assert!(s.work_queue_release("w", "a1", "", c.attempts, "cannot do this", 2_000).unwrap().is_some());

        let back = s.work_queue_get("w").unwrap().unwrap();
        assert_eq!(back.state, work_state::OPEN);
        assert_eq!(back.attempts, 1, "a voluntary release still consumed an attempt");
        assert_eq!(s.work_queue_claim(&any("a2"), 3_000, 60_000).unwrap().unwrap().id, "w");
    }

    /// Codex P2 on PR #2898: releasing on the FINAL allowed attempt used to
    /// return the row to `open` unconditionally, so a hot-potato item could
    /// cycle claim→release→claim forever — the reaper cannot park it, because
    /// a released row is no longer `claimed`. That silently defeated the
    /// attempt bound for precisely the case it exists to bound.
    #[test]
    fn releasing_on_the_final_attempt_fails_the_item_instead_of_reopening_it() {
        let (s, _d) = store();
        let mut hot = item("w", "nobody can do this");
        hot.max_attempts = 2;
        s.work_queue_enqueue(&hot).unwrap();

        let c1 = s.work_queue_claim(&any("a1"), 1_000, 60_000).unwrap().unwrap();
        assert!(s.work_queue_release("w", "a1", "", c1.attempts, "not for me", 1_500).unwrap().is_some());
        assert_eq!(s.work_queue_get("w").unwrap().unwrap().state, work_state::OPEN,
                   "attempt 1 of 2 — still has a life left");

        let c2 = s.work_queue_claim(&any("a2"), 2_000, 60_000).unwrap().unwrap();
        assert_eq!(c2.attempts, 2, "final allowed attempt");
        assert!(s.work_queue_release("w", "a2", "", c2.attempts, "nor me", 2_500).unwrap().is_some());

        let dead = s.work_queue_get("w").unwrap().unwrap();
        assert_eq!(dead.state, work_state::FAILED, "exhausted release must park, not reopen");
        assert!(
            s.work_queue_claim(&any("a3"), 3_000, 60_000).unwrap().is_none(),
            "the cycle must be broken, not merely slowed"
        );
    }

    #[test]
    fn a_hand_back_returns_the_task_with_its_attempt_and_is_not_offered_to_the_same_agent_again() {
        let (s, _d) = store();
        let mut hot = item("w", "hot");
        hot.max_attempts = 2;
        s.work_queue_enqueue(&hot).unwrap();
        // Three agents hand it back in turn: no real attempt was used, so it is never parked as failed.
        for (who, at) in [("lazo", 1_500), ("korp", 2_500), ("posa", 3_500)] {
            let c = s.work_queue_claim(&any(who), at, 60_000).unwrap().expect(who);
            assert_eq!(c.attempts, 1, "{who}: the attempt is given back each time");
            assert!(s.work_queue_hand_back("w", who, "", c.attempts, "outside my seat", at + 100).unwrap().is_some());
            let back = s.work_queue_get("w").unwrap().unwrap();
            assert_eq!((back.state.as_str(), back.attempts, back.result.as_str()), ("open", 0, "outside my seat"));
            assert!(s.work_queue_claim(&any(who), at + 200, 60_000).unwrap().is_none(), "{who} is not offered it again");
        }
        // Someone who has not handed it back still takes it.
        assert!(s.work_queue_claim(&any("agenta"), 4_000, 60_000).unwrap().is_some());
    }

    #[test]
    fn a_task_aimed_at_the_agent_is_its_own_again_after_a_hand_back_and_the_reminder_stays_quiet() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "pool")).unwrap();
        let c = s.work_queue_claim(&any("lazo"), 1_000, 60_000).unwrap().unwrap();
        assert!(s.work_queue_hand_back("w", "lazo", "", c.attempts, "outside my seat", 1_100).unwrap().is_some());
        assert!(s.work_queue_claim(&any("lazo"), 1_200, 60_000).unwrap().is_none(), "unaimed: skipped");
        // The task is later aimed at the agent that handed it back: an unnamed claim returns it.
        {
            let conn = s.conn().lock().unwrap();
            conn.execute("UPDATE db_work_queue SET target_agent = 'lazo' WHERE id = 'w'", []).unwrap();
        }
        assert!(s.work_queue_claim(&any("lazo"), 1_300, 60_000).unwrap().is_some(), "aimed at it: its own again");
        // The idle reminder never names a task the agent handed back, however long ago.
        assert!(s.work_recently_released_by("w", "lazo", 1_000_000_000, 3_600_000).unwrap());
        assert!(!s.work_recently_released_by("w", "korp", 1_000_000_000, 3_600_000).unwrap());
    }

    #[test]
    fn a_hand_back_by_a_stale_or_other_holder_changes_nothing() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "t")).unwrap();
        let c = s.work_queue_claim(&any("a1"), 1_500, 60_000).unwrap().unwrap();
        assert!(s.work_queue_hand_back("w", "impostor", "", c.attempts, "no", 2_000).unwrap().is_none());
        assert!(s.work_queue_hand_back("w", "a1", "", c.attempts + 1, "stale", 2_000).unwrap().is_none());
        assert_eq!(s.work_queue_get("w").unwrap().unwrap().state, work_state::CLAIMED);
    }

    /// Defence in depth for the same finding: even if a row somehow reaches
    /// `open` with its attempts already spent, the claim query itself must
    /// refuse it rather than trusting release/reap to have parked it.
    #[test]
    fn an_open_row_with_exhausted_attempts_is_not_claimable() {
        let (s, _d) = store();
        let mut spent = item("w", "already spent");
        spent.max_attempts = 1;
        s.work_queue_enqueue(&spent).unwrap();

        // Force the state release/reap would normally never leave behind.
        s.work_queue_claim(&any("a1"), 1_000, 60_000).unwrap().unwrap();
        {
            let conn = s.conn().lock().unwrap();
            conn.execute(
                "UPDATE db_work_queue SET state = 'open', claimed_by = '' WHERE id = 'w'",
                [],
            )
            .unwrap();
        }

        assert!(
            s.work_queue_claim(&any("a2"), 2_000, 60_000).unwrap().is_none(),
            "attempts >= max_attempts must fail closed at the claim query"
        );
    }

    #[test]
    fn cancel_removes_an_item_from_circulation_from_either_state() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("o", "open one")).unwrap();
        s.work_queue_enqueue(&item("c", "claimed one")).unwrap();
        // Cancel "o" out of the way so the claim below deterministically takes "c".
        assert!(s.work_queue_cancel("o", "not needed", 1_500).unwrap());
        s.work_queue_claim(&any("a1"), 2_000, 60_000).unwrap().unwrap();

        assert!(s.work_queue_cancel("c", "superseded", 2_500).unwrap());
        assert_eq!(s.work_queue_get("c").unwrap().unwrap().state, work_state::CANCELLED);
        assert!(s.work_queue_claim(&any("a2"), 3_000, 60_000).unwrap().is_none());
        // A second cancel is a no-op, not an error.
        assert!(!s.work_queue_cancel("c", "again", 3_000).unwrap());
    }

    #[test]
    fn a_completed_item_is_never_reaped_or_reclaimed() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("w", "finished")).unwrap();
        let c = s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
        assert!(s.work_queue_complete("w", "a1", "", c.attempts, "ok", 1_500).unwrap().is_some());

        assert_eq!(s.work_queue_reap(9_999).unwrap(), (0, 0), "a done row has no live lease");
        assert!(s.work_queue_claim(&any("a2"), 9_999, 60_000).unwrap().is_none());
    }

    #[test]
    fn list_filters_by_state_and_respects_the_limit() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("a", "a")).unwrap();
        s.work_queue_enqueue(&item("b", "b")).unwrap();
        s.work_queue_claim(&any("x"), 2_000, 60_000).unwrap().unwrap();

        assert_eq!(s.work_queue_list("", 10).unwrap().len(), 2);
        assert_eq!(s.work_queue_list(work_state::CLAIMED, 10).unwrap().len(), 1);
        assert_eq!(s.work_queue_list(work_state::OPEN, 10).unwrap().len(), 1);
        assert_eq!(s.work_queue_list("", 1).unwrap().len(), 1);
    }

    #[test]
    fn enqueue_rejects_a_duplicate_id_rather_than_silently_overwriting() {
        let (s, _d) = store();
        s.work_queue_enqueue(&item("dup", "first")).unwrap();
        assert!(s.work_queue_enqueue(&item("dup", "second")).is_err());
        assert_eq!(s.work_queue_get("dup").unwrap().unwrap().title, "first");
    }
}
