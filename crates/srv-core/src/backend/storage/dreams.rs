// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The record of Dreams: one row per pass of the memory organizer, and one row per file operation it proposes
//! (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9, build step 1).
//!
//! A dream changes nothing by being recorded: it is a proposal until a person applies it. So the record keeps each
//! operation's base text and new text beside its base hash, which is what lets the Memory tab show a diff and revert an
//! applied dream long after the memory's own version history has been pruned (50 versions a file, 90 days). Nothing here
//! prunes a dream.
//!
//! It lives in the always-global identity store, beside the job-run ledger, so every channel and version on this computer
//! sees one record, and it is created on every open with no schema version bump (see `work_claims::SCHEMA`): an older build
//! ignores the tables.
//!
//! This module stores and moves a dream between states; it runs no model, reads no memory file and applies nothing.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::StoreError;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_dreams (
        id             TEXT PRIMARY KEY,
        memory_kind    TEXT NOT NULL,
        agent_id       TEXT NOT NULL DEFAULT '',
        trigger_kind   TEXT NOT NULL,
        state          TEXT NOT NULL,
        hold_reason    TEXT NOT NULL DEFAULT '',
        error          TEXT NOT NULL DEFAULT '',
        model          TEXT NOT NULL DEFAULT '',
        account_id     TEXT NOT NULL DEFAULT '',
        requested_by   TEXT NOT NULL DEFAULT '',
        read_set       TEXT NOT NULL DEFAULT '[]',
        caps_hit       TEXT NOT NULL DEFAULT '[]',
        input_tokens   INTEGER NOT NULL DEFAULT 0,
        output_tokens  INTEGER NOT NULL DEFAULT 0,
        cost_usd       REAL NOT NULL DEFAULT 0,
        cost_known     INTEGER NOT NULL DEFAULT 0,
        created_at_ms  INTEGER NOT NULL,
        started_at_ms  INTEGER,
        ended_at_ms    INTEGER,
        decided_at_ms  INTEGER,
        decided_by     TEXT NOT NULL DEFAULT '',
        scope          TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_ids_dreams_created ON db_dreams(created_at_ms);
    CREATE INDEX IF NOT EXISTS idx_ids_dreams_memory ON db_dreams(memory_kind, agent_id, created_at_ms);
    CREATE INDEX IF NOT EXISTS idx_ids_dreams_state ON db_dreams(state);
    CREATE TABLE IF NOT EXISTS db_dream_ops (
        id                 TEXT PRIMARY KEY,
        dream_id           TEXT NOT NULL,
        seq                INTEGER NOT NULL,
        op                 TEXT NOT NULL,
        filename           TEXT NOT NULL,
        merged_from        TEXT NOT NULL DEFAULT '[]',
        base_hash          TEXT NOT NULL DEFAULT '',
        base_text          TEXT NOT NULL DEFAULT '',
        new_text           TEXT NOT NULL DEFAULT '',
        reason             TEXT NOT NULL DEFAULT '',
        evidence           TEXT NOT NULL DEFAULT '[]',
        flags              TEXT NOT NULL DEFAULT '[]',
        applied_version_id TEXT NOT NULL DEFAULT '',
        merged_bases       TEXT NOT NULL DEFAULT '[]'
    );
    CREATE UNIQUE INDEX IF NOT EXISTS idx_ids_dream_ops_seq ON db_dream_ops(dream_id, seq);
    CREATE TABLE IF NOT EXISTS db_dream_checks (
        op_id         TEXT PRIMARY KEY,
        dream_id      TEXT NOT NULL,
        outcome       TEXT NOT NULL,
        refused_by    TEXT NOT NULL DEFAULT '',
        why           TEXT NOT NULL DEFAULT '',
        problems      TEXT NOT NULL DEFAULT '[]',
        checker_model TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_ids_dream_checks_dream ON db_dream_checks(dream_id);
    CREATE TABLE IF NOT EXISTS db_dream_undos (
        op_id      TEXT PRIMARY KEY,
        dream_id   TEXT NOT NULL,
        undone_by  TEXT NOT NULL DEFAULT '',
        undone_at_ms INTEGER NOT NULL,
        restored   INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_ids_dream_undos_dream ON db_dream_undos(dream_id);";

/// Columns added after the tables' first shape, run on every open as the other stores' are: a table an earlier build
/// created gains them, and "duplicate column" is the column already being there.
const COLUMNS: [&str; 3] = [
    "ALTER TABLE db_dream_ops ADD COLUMN merged_bases TEXT NOT NULL DEFAULT '[]'",
    "ALTER TABLE db_dreams ADD COLUMN scope TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE db_dream_runs ADD COLUMN asked_model TEXT NOT NULL DEFAULT ''",
];

/// Create the tables, then add any column an earlier build's table lacks.
pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    // The record of retiring lost agents is kept beside the record of passes, so it is created wherever that is.
    super::agent_retirements::apply_schema(conn)?;
    // So is the daily snapshot of what each memory holds, which the metrics view draws its trend from.
    super::dream_snapshots::apply_schema(conn)?;
    // And the layer a history dream writes of what it understood, kept apart from the record it read.
    super::history_layer::apply_schema(conn)?;
    // And the offers between agents (Pollination), which are rows here and never files in a memory.
    super::pollination_offers::apply_schema(conn)?;
    // And which runner made each attempt of a pass (SPEC_DREAMS_ANY_RUNNER §4.1).
    super::dream_runs::apply_schema(conn)?;
    super::dream_trust_rows::apply_schema(conn)?;
    super::migrations::apply_additive_columns(conn, COLUMNS)
}

/// Which memory a dream tidies.
pub mod memory_kind {
    /// One agent's personal memory (`agent_id` says whose).
    pub const PERSONAL: &str = "personal";
    /// Global Memory (`agent_id` is empty).
    pub const GLOBAL: &str = "global";
}

/// What queued a dream (§3). `person` is "Dream now".
pub mod trigger {
    pub const COMPACTION: &str = "compaction";
    pub const IDLE: &str = "idle";
    pub const BUILT_UP: &str = "built_up";
    pub const NIGHTLY: &str = "nightly";
    pub const PERSON: &str = "person";
    /// A pass that reads the messages the history layer's entries stand on and proposes lessons (v2 §5.6).
    pub const LESSONS: &str = "lessons";
}

/// The hold reason a dream carries from the moment an apply begins to write its files (`dream_mark_applying`) until that
/// apply finishes or the dream is reverted: one that stopped part way keeps it, `ready` again.
pub const APPLYING: &str = "applying";

/// A dream's states (§9; v2 §2.1). `held` carries a `hold_reason`, `failed` and `refused` an `error`.
///
/// v2 adds `checking` (proposed and recorded, the second model reading it, or an autonomous apply running), `refused` (a
/// check stopped it: nothing was applied) and `partly_applied` (some operations were refused, the rest applied).
pub mod state {
    pub const QUEUED: &str = "queued";
    pub const RUNNING: &str = "running";
    pub const CHECKING: &str = "checking";
    pub const READY: &str = "ready";
    pub const APPLIED: &str = "applied";
    pub const PARTLY: &str = "partly_applied";
    pub const REFUSED: &str = "refused";
    pub const REJECTED: &str = "rejected";
    pub const REVERTED: &str = "reverted";
    pub const HELD: &str = "held";
    pub const FAILED: &str = "failed";

    /// Where a dream may go from `from`. A decided dream (rejected, reverted, refused, failed) never moves again; an
    /// applied or partly applied one can only be reverted; a held one goes back to the queue when what held it passes.
    /// A `checking` dream goes to `ready` when it waits for a person (review mode, or an apply that stopped half way).
    pub fn can_move(from: &str, to: &str) -> bool {
        match from {
            QUEUED => matches!(to, RUNNING | HELD),
            RUNNING => matches!(to, READY | HELD | FAILED | CHECKING),
            CHECKING => matches!(to, READY | APPLIED | PARTLY | REFUSED | FAILED),
            HELD => matches!(to, QUEUED),
            // Reverted from `ready`: an apply that stopped part way, taken back.
            READY => matches!(to, APPLIED | PARTLY | REJECTED | REVERTED),
            // A person applying a refused operation anyway.
            REFUSED => matches!(to, PARTLY),
            APPLIED | PARTLY => matches!(to, REVERTED),
            _ => false,
        }
    }

    /// A dream that has written files and can be undone.
    pub fn is_applied(s: &str) -> bool {
        s == APPLIED || s == PARTLY
    }
}

/// What the checks said of one operation.
pub mod verdict {
    /// Every check passed: the operation may be applied.
    pub const APPROVED: &str = "approved";
    /// A check stopped it: it is recorded and never applied by a pass. `by` says which.
    pub const REFUSED: &str = "refused";
    /// No second check was made (review mode with no checker reachable): a person decides.
    pub const UNCHECKED: &str = "unchecked";
    /// What refused it.
    pub const BY_FLAG: &str = "flag";
    pub const BY_CHECKER: &str = "checker";
    pub const BY_RULE: &str = "rule";
    /// How the reason begins when the second check could not be made or read: nobody judged the operations.
    pub const CHECK_FAILED: &str = "check failed";
}

/// A file operation a dream proposes (§2.5).
pub mod op {
    pub const ADD: &str = "add";
    pub const MERGE: &str = "merge";
    pub const REWRITE: &str = "rewrite";
    pub const REMOVE: &str = "remove";
}

/// One pass of the organizer. The JSON fields (`read_set`, `caps_hit`) are written and read by the runner and the UI;
/// the store keeps them as text and does not look inside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dream {
    pub id: String,
    pub memory_kind: String,
    pub agent_id: String,
    pub trigger_kind: String,
    pub state: String,
    pub hold_reason: String,
    pub error: String,
    pub model: String,
    pub account_id: String,
    pub requested_by: String,
    pub read_set: String,
    pub caps_hit: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: f64,
    pub cost_known: bool,
    pub created_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub decided_at_ms: Option<i64>,
    pub decided_by: String,
    /// The input scope a Move in pass reads, as JSON; empty for a dream of the agent's own memory files.
    pub scope: String,
}

impl Dream {
    /// The pass was refused because its second check could not be made or read, not for what it proposed.
    pub fn check_failed(&self) -> bool {
        self.state == state::REFUSED && self.error.starts_with(verdict::CHECK_FAILED)
    }

    /// A queued dream with nothing read yet.
    pub fn queued(
        id: &str,
        memory_kind: &str,
        agent_id: &str,
        trigger_kind: &str,
        created_at_ms: i64,
    ) -> Self {
        Self {
            id: id.into(),
            memory_kind: memory_kind.into(),
            agent_id: agent_id.into(),
            trigger_kind: trigger_kind.into(),
            state: state::QUEUED.into(),
            hold_reason: String::new(),
            error: String::new(),
            model: String::new(),
            account_id: String::new(),
            requested_by: String::new(),
            read_set: "[]".into(),
            caps_hit: "[]".into(),
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: 0.0,
            cost_known: false,
            created_at_ms,
            started_at_ms: None,
            ended_at_ms: None,
            decided_at_ms: None,
            decided_by: String::new(),
            scope: String::new(),
        }
    }
}

/// One operation of a dream's proposal, on one file. `base_hash` is the head version's content hash the pass read, which
/// apply compares with the head at apply time (§2.6); `base_text` and `new_text` are kept with the record so the diff
/// and a revert do not depend on the memory's own version history. `evidence` and `flags` are JSON (§6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DreamOp {
    pub id: String,
    pub dream_id: String,
    pub seq: i64,
    pub op: String,
    pub filename: String,
    pub merged_from: String,
    pub base_hash: String,
    pub base_text: String,
    pub new_text: String,
    pub reason: String,
    pub evidence: String,
    pub flags: String,
    /// The memory version that applying this operation wrote; empty until it is applied.
    pub applied_version_id: String,
    /// What a `merge` read of the files it merges away, as JSON `[{"file","hash","text"}]` in the order of `merged_from`
    /// (`[]` for any other operation): apply checks each is still at that hash, and a revert puts that text back.
    pub merged_bases: String,
}

/// What the checks decided about one operation (`verdict::*`). `problems` is JSON, the checker's own list for the operation
/// (`[{"kind","quote","checked","note"}]`); `checker_model` is the model that read it, empty when none did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpCheck {
    pub op_id: String,
    pub outcome: String,
    pub by: String,
    pub why: String,
    pub problems: String,
    pub checker_model: String,
}

impl OpCheck {
    pub fn approved(op_id: &str, problems: &str, checker_model: &str) -> Self {
        Self { op_id: op_id.into(), outcome: verdict::APPROVED.into(), by: String::new(), why: String::new(), problems: problems.into(), checker_model: checker_model.into() }
    }

    pub fn refused(op_id: &str, by: &str, why: &str, problems: &str, checker_model: &str) -> Self {
        Self { op_id: op_id.into(), outcome: verdict::REFUSED.into(), by: by.into(), why: why.into(), problems: problems.into(), checker_model: checker_model.into() }
    }

    /// Approved with no checker: srv wrote the operation itself, so it says nothing about the model that proposed the pass.
    pub fn srv_wrote(&self) -> bool {
        self.outcome == verdict::APPROVED && self.checker_model.is_empty()
    }

    pub fn unchecked(op_id: &str, why: &str) -> Self {
        Self { op_id: op_id.into(), outcome: verdict::UNCHECKED.into(), by: String::new(), why: why.into(), problems: "[]".into(), checker_model: String::new() }
    }
}

/// What a pass reports when its model call ends. `cost` is `None` when the price is not known (a login's quota is not dollars).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DreamResult {
    pub model: String,
    pub account_id: String,
    pub read_set: String,
    pub caps_hit: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost: Option<f64>,
}

const DREAM_COLS: &str = "id, memory_kind, agent_id, trigger_kind, state, hold_reason, error, model, account_id, \
     requested_by, read_set, caps_hit, input_tokens, output_tokens, cost_usd, cost_known, created_at_ms, started_at_ms, \
     ended_at_ms, decided_at_ms, decided_by, scope";
const OP_COLS: &str = "id, dream_id, seq, op, filename, merged_from, base_hash, base_text, new_text, reason, evidence, \
     flags, applied_version_id, merged_bases";

fn dream_from(r: &Row<'_>) -> rusqlite::Result<Dream> {
    Ok(Dream {
        id: r.get(0)?,
        memory_kind: r.get(1)?,
        agent_id: r.get(2)?,
        trigger_kind: r.get(3)?,
        state: r.get(4)?,
        hold_reason: r.get(5)?,
        error: r.get(6)?,
        model: r.get(7)?,
        account_id: r.get(8)?,
        requested_by: r.get(9)?,
        read_set: r.get(10)?,
        caps_hit: r.get(11)?,
        input_tokens: r.get(12)?,
        output_tokens: r.get(13)?,
        cost_usd: r.get(14)?,
        cost_known: r.get::<_, i64>(15)? != 0,
        created_at_ms: r.get(16)?,
        started_at_ms: r.get(17)?,
        ended_at_ms: r.get(18)?,
        decided_at_ms: r.get(19)?,
        decided_by: r.get(20)?,
        scope: r.get(21)?,
    })
}

fn op_from(r: &Row<'_>) -> rusqlite::Result<DreamOp> {
    Ok(DreamOp {
        id: r.get(0)?,
        dream_id: r.get(1)?,
        seq: r.get(2)?,
        op: r.get(3)?,
        filename: r.get(4)?,
        merged_from: r.get(5)?,
        base_hash: r.get(6)?,
        base_text: r.get(7)?,
        new_text: r.get(8)?,
        reason: r.get(9)?,
        evidence: r.get(10)?,
        flags: r.get(11)?,
        applied_version_id: r.get(12)?,
        merged_bases: r.get(13)?,
    })
}

impl Store {
    /// Record a dream. The id is the caller's; a second insert of the same id is an error, so a dream is never recorded twice.
    pub fn dream_insert(&self, d: &Dream) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &format!("INSERT INTO db_dreams ({DREAM_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)"),
            params![
                d.id, d.memory_kind, d.agent_id, d.trigger_kind, d.state, d.hold_reason, d.error, d.model, d.account_id,
                d.requested_by, d.read_set, d.caps_hit, d.input_tokens, d.output_tokens, d.cost_usd, d.cost_known as i64,
                d.created_at_ms, d.started_at_ms, d.ended_at_ms, d.decided_at_ms, d.decided_by, d.scope,
            ],
        )?;
        drop(conn);
        self.notify_dream_changed();
        Ok(())
    }

    pub fn dream_get(&self, id: &str) -> Result<Option<Dream>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                &format!("SELECT {DREAM_COLS} FROM db_dreams WHERE id = ?1"),
                params![id],
                dream_from,
            )
            .optional()?)
    }

    /// Newest first, by creation time and then id. `memory_kind` and `agent_id` narrow the list (an agent's personal dreams,
    /// or Global's); `before` continues a page from the last dream shown, as its `(created_at_ms, id)`, so dreams made in
    /// the same millisecond are neither repeated nor skipped across a page boundary.
    pub fn dream_list(
        &self,
        memory_kind: Option<&str>,
        agent_id: Option<&str>,
        before: Option<(i64, &str)>,
        limit: usize,
    ) -> Result<Vec<Dream>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {DREAM_COLS} FROM db_dreams
             WHERE (?1 IS NULL OR memory_kind = ?1) AND (?2 IS NULL OR agent_id = ?2)
               AND (?3 IS NULL OR created_at_ms < ?3 OR (created_at_ms = ?3 AND id < ?4))
             ORDER BY created_at_ms DESC, id DESC LIMIT ?5"
        ))?;
        let rows = stmt.query_map(
            params![memory_kind, agent_id, before.map(|(ms, _)| ms), before.map(|(_, id)| id), limit.clamp(1, 500) as i64],
            dream_from,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Every dream of `memory_kind` asked by a name starting with `prefix` that was created or ended at or after `since_ms` or is
    /// in one of `states`, newest first. No page limit: an old one still open must not be pushed out by newer dreams.
    pub fn dream_asked(&self, memory_kind: &str, prefix: &str, since_ms: i64, states: &[&str]) -> Result<Vec<Dream>, StoreError> {
        use rusqlite::types::Value;
        let marks = (0..states.len()).map(|i| format!("?{}", i + 4)).collect::<Vec<_>>().join(",");
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {DREAM_COLS} FROM db_dreams
             WHERE memory_kind = ?1 AND substr(requested_by, 1, length(?2)) = ?2 AND (created_at_ms >= ?3 OR ended_at_ms >= ?3 OR state IN ({marks}))
             ORDER BY created_at_ms DESC, id DESC"
        ))?;
        let mut args = vec![Value::from(memory_kind.to_string()), Value::from(prefix.to_string()), Value::from(since_ms)];
        args.extend(states.iter().map(|s| Value::from(s.to_string())));
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), dream_from)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The pass of `agent_id` that read its memory last: of the dreams in one of `states`, the one that started latest (a pass
    /// that never started falls back to its end, then its creation). One whose check failed (`Dream::check_failed`) is passed
    /// over: what it read came to nothing. Asked of the record directly, so newer held or failed dreams cannot push it out of
    /// a page of the newest few.
    pub fn dream_last_read(&self, memory_kind: &str, agent_id: &str, states: &[&str]) -> Result<Option<Dream>, StoreError> {
        let marks = (0..states.len()).map(|i| format!("?{}", i + 5)).collect::<Vec<_>>().join(",");
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {DREAM_COLS} FROM db_dreams WHERE memory_kind = ?1 AND agent_id = ?2 AND state IN ({marks})
               AND NOT (state = ?3 AND instr(error, ?4) = 1)
             ORDER BY COALESCE(started_at_ms, ended_at_ms, created_at_ms) DESC, id DESC LIMIT 1"
        ))?;
        let args = [memory_kind, agent_id, state::REFUSED, verdict::CHECK_FAILED].into_iter().chain(states.iter().copied());
        Ok(stmt.query_row(rusqlite::params_from_iter(args), dream_from).optional()?)
    }

    /// The applied operations of `agent_id`'s dreams, decided at or after `since_ms`, that took a file away (a remove, or a
    /// merge that took its sources): the deletions a pass made itself, which are no change to the memory it left.
    pub fn dream_applied_deletions(&self, memory_kind: &str, agent_id: &str, since_ms: i64) -> Result<Vec<DreamOp>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {OP_COLS} FROM db_dream_ops WHERE op IN (?1, ?2) AND applied_version_id != ''
               AND dream_id IN (SELECT id FROM db_dreams WHERE memory_kind = ?3 AND agent_id = ?4 AND decided_at_ms >= ?5)
             ORDER BY dream_id, seq"
        ))?;
        let rows = stmt.query_map(params![op::REMOVE, op::MERGE, memory_kind, agent_id, since_ms], op_from)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Move a dream from `from` to `to` in one conditional update, so two callers that both saw it queued cannot both start
    /// it. `Ok(false)` when it was no longer in `from`, or the move is not one `state::can_move` allows. `detail` is the
    /// hold reason for `held`, the error for `failed`, and ignored otherwise. A move out of `running` or `checking`, or from
    /// `queued` to `held`, stamps `ended_at_ms`, a move into `running` `started_at_ms`, and a decision (applied, rejected,
    /// reverted) `decided_at_ms` and `decided_by`.
    /// The `APPLYING` mark stays on a dream moved to `ready`; every other move replaces the hold reason.
    pub fn dream_move(
        &self,
        id: &str,
        from: &str,
        to: &str,
        detail: &str,
        by: &str,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        if !state::can_move(from, to) {
            return Ok(false);
        }
        let hold = if to == state::HELD { detail } else { "" };
        let error = if matches!(to, state::FAILED | state::REFUSED) { detail } else { "" };
        let decided = matches!(to, state::APPLIED | state::PARTLY | state::REJECTED | state::REVERTED | state::REFUSED);
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_dreams SET state = ?3, error = ?5,
                 hold_reason = CASE WHEN ?3 = 'ready' AND hold_reason = ?9 THEN hold_reason ELSE ?4 END,
                 started_at_ms = CASE WHEN ?3 = 'running' THEN ?8 ELSE started_at_ms END,
                 ended_at_ms = CASE WHEN ?2 IN ('running', 'checking') OR (?2 = 'queued' AND ?3 = 'held') THEN ?8 ELSE ended_at_ms END,
                 decided_at_ms = CASE WHEN ?6 THEN ?8 ELSE decided_at_ms END,
                 decided_by = CASE WHEN ?6 THEN ?7 ELSE decided_by END
             WHERE id = ?1 AND state = ?2",
            params![id, from, to, hold, error, decided, by, now_ms, APPLYING],
        )?;
        drop(conn);
        if n == 1 {
            self.notify_dream_changed();
        }
        Ok(n == 1)
    }

    /// What a pass read, what it cost and which model and account it used, written when the model call ends.
    pub fn dream_set_result(&self, id: &str, r: &DreamResult) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_dreams SET model = ?2, account_id = ?3, read_set = ?4, caps_hit = ?5, input_tokens = ?6,
                 output_tokens = ?7, cost_usd = ?8, cost_known = ?9 WHERE id = ?1",
            params![id, r.model, r.account_id, r.read_set, r.caps_hit, r.input_tokens, r.output_tokens, r.cost.unwrap_or(0.0), r.cost.is_some() as i64],
        )?;
        Ok(n == 1)
    }

    /// Record a dream's proposed operations, numbered in the order given, all or none. A dream's proposal is written once:
    /// a second call for the same dream fails on the `(dream_id, seq)` index.
    pub fn dream_ops_insert(&self, dream_id: &str, ops: &[DreamOp]) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for (i, o) in ops.iter().enumerate() {
            tx.execute(
                &format!("INSERT INTO db_dream_ops ({OP_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)"),
                params![
                    o.id, dream_id, i as i64, o.op, o.filename, o.merged_from, o.base_hash, o.base_text, o.new_text, o.reason,
                    o.evidence, o.flags, o.applied_version_id, o.merged_bases,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A dream's operations, in the order they were proposed.
    pub fn dream_ops(&self, dream_id: &str) -> Result<Vec<DreamOp>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {OP_COLS} FROM db_dream_ops WHERE dream_id = ?1 ORDER BY seq"
        ))?;
        let rows = stmt.query_map(params![dream_id], op_from)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Note the memory version an applied operation wrote, so a revert knows what to undo. Only an operation not yet
    /// applied takes one: `Ok(false)` when it already has a version or does not exist.
    pub fn dream_op_set_applied(&self, op_id: &str, version_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_dream_ops SET applied_version_id = ?2 WHERE id = ?1 AND applied_version_id = ''",
            params![op_id, version_id],
        )?;
        Ok(n == 1)
    }

    /// Change what an operation not yet applied will write: srv takes a line of its own back out before the apply.
    pub fn dream_op_set_new_text(&self, op_id: &str, new_text: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE db_dream_ops SET new_text = ?2 WHERE id = ?1 AND applied_version_id = ''", params![op_id, new_text])?;
        Ok(())
    }

    /// Record what the checks decided about a dream's operations, all or none. An operation has one decision: a second
    /// call naming the same operation fails.
    pub fn dream_checks_insert(&self, dream_id: &str, checks: &[OpCheck]) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for c in checks {
            // Only an operation of this dream takes a decision: one named under another dream would be stored and never read.
            let n = tx.execute(
                "INSERT INTO db_dream_checks (op_id, dream_id, outcome, refused_by, why, problems, checker_model)
                 SELECT ?1,?2,?3,?4,?5,?6,?7 WHERE EXISTS (SELECT 1 FROM db_dream_ops WHERE id = ?1 AND dream_id = ?2)",
                params![c.op_id, dream_id, c.outcome, c.by, c.why, c.problems, c.checker_model],
            )?;
            if n != 1 {
                return Err(StoreError::Other(format!("operation {} is not an operation of dream {dream_id}", c.op_id)));
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Name the checker that read a dream's operations, where their rows carry a placeholder: a pass whose checker was picked
    /// after its proposer answered knows the model only once the check is over. Returns how many rows changed.
    pub fn dream_checks_set_model(&self, dream_id: &str, from: &str, to: &str) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_dream_checks SET checker_model = ?3 WHERE dream_id = ?1 AND checker_model = ?2", params![dream_id, from, to])?)
    }

    /// What the checks decided about a dream's operations. An operation with no row was never checked (a v1 dream).
    pub fn dream_checks(&self, dream_id: &str) -> Result<Vec<OpCheck>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT c.op_id, c.outcome, c.refused_by, c.why, c.problems, c.checker_model FROM db_dream_checks c
             JOIN db_dream_ops o ON o.id = c.op_id WHERE c.dream_id = ?1 ORDER BY o.seq",
        )?;
        let rows = stmt.query_map(params![dream_id], |r| {
            Ok(OpCheck { op_id: r.get(0)?, outcome: r.get(1)?, by: r.get(2)?, why: r.get(3)?, problems: r.get(4)?, checker_model: r.get(5)? })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Note that an applied operation was undone, by whom and whether by a restore (a new version over later edits). One
    /// undo per operation: `Ok(false)` when it already has one.
    pub fn dream_op_set_undone(&self, op_id: &str, dream_id: &str, by: &str, restored: bool, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "INSERT OR IGNORE INTO db_dream_undos (op_id, dream_id, undone_by, undone_at_ms, restored) VALUES (?1,?2,?3,?4,?5)",
            params![op_id, dream_id, by, now_ms, restored as i64],
        )?;
        Ok(n == 1)
    }

    /// The operations of a dream that were undone, by their ids.
    pub fn dream_undone(&self, dream_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT op_id FROM db_dream_undos WHERE dream_id = ?1")?;
        let rows = stmt.query_map(params![dream_id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Add what a second call used to the dream's totals (the checker's tokens and cost). The cost stays known only while every
    /// call of the pass was priced: a total with an unpriced call in it is not a price.
    pub fn dream_add_usage(&self, id: &str, input_tokens: i64, output_tokens: i64, cost: Option<f64>) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_dreams SET input_tokens = input_tokens + ?2, output_tokens = output_tokens + ?3,
                 cost_usd = cost_usd + ?4, cost_known = CASE WHEN ?5 AND cost_known = 1 THEN 1 ELSE 0 END WHERE id = ?1",
            params![id, input_tokens, output_tokens, cost.unwrap_or(0.0), cost.is_some()],
        )?;
        Ok(n == 1)
    }

    /// Note, before its first file is written, that an apply of a dream has begun: the automatic one of a `checking` dream,
    /// or a person's of a `ready` one. A srv that quits or an error part way leaves this on the dream, so it is handed to a
    /// person rather than failed, and is not rejected with files already changed. `Ok(false)` when the dream is neither.
    pub fn dream_mark_applying(&self, id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_dreams SET hold_reason = ?2 WHERE id = ?1 AND state IN (?3, ?4)",
            params![id, APPLYING, state::CHECKING, state::READY],
        )?;
        Ok(n == 1)
    }

    /// Add one line to what the pass tells the person (`caps_hit`, a JSON list of sentences).
    pub fn dream_note(&self, id: &str, line: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let Some(old) = conn.query_row("SELECT caps_hit FROM db_dreams WHERE id = ?1", params![id], |r| r.get::<_, String>(0)).optional()? else {
            return Ok(false);
        };
        let mut list: Vec<String> = serde_json::from_str(&old).unwrap_or_default();
        list.push(line.to_string());
        let n = conn.execute("UPDATE db_dreams SET caps_hit = ?2 WHERE id = ?1", params![id, serde_json::json!(list).to_string()])?;
        Ok(n == 1)
    }
}

#[cfg(test)]
#[path = "dreams_tests.rs"]
mod tests;
